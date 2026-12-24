//! What the `.pc` files that a CMake build installed say about the package:
//! `pkg-config` under `[exports]`. Only the files of the install prefix are
//! read, never those of the system, and nothing is asked of a `pkg-config` program.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use super::file::{PcFile, PcFileError};
use super::flags::{self, Link, LinkItem};
use super::search::Defaults;
use super::{ModuleName, ModulePattern};

/// A `.pc` file of the prefix, as read from disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleFile {
    pub path: PathBuf,
    pub text: String,
}

/// What fracht needs of an install to read its modules.
pub struct Install<'a> {
    /// The directory the package was installed into, where it is now.
    pub prefix: &'a Path,
    /// Every `.pc` file below `lib/pkgconfig`, `lib64/pkgconfig` and `share/pkgconfig`
    /// of the prefix, by module name.
    pub files: &'a BTreeMap<String, ModuleFile>,
    /// Whether the prefix holds the library `name`, as a shared library for a
    /// shared package and as an archive otherwise.
    pub holds_library: &'a dyn Fn(&str) -> bool,
    /// The libraries of the package's dependencies, which are linked anyway:
    /// a `Libs.private: -lz` that the dependency zlib provides is not a system library.
    pub provided: &'a BTreeSet<String>,
    /// Whether the package is built as a shared library, which carries
    /// its private requirements itself.
    pub shared: bool,
}

/// A remark on what was left out, for the user to see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// Said only with `-v`; the others point at something the user should look at.
    pub verbose: bool,
    pub text: String,
}

/// What the chosen modules and the ones they require provide.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstalledExports {
    /// Library names in link order.
    pub libs: Vec<String>,
    /// Every library the modules ask the linker for, those of the prefix, of the
    /// dependencies and of the system alike, in the order of `-l`.
    pub asked_for: Vec<String>,
    pub system_libs: Vec<String>,
    /// As `NAME` or `NAME=value`.
    pub defines: Vec<String>,
    /// Directories below the prefix, written with `/`; `include` is `include`.
    pub include_dirs: Vec<String>,
    /// Arguments of the link line that are no library, such as `-framework Cocoa`.
    pub link_flags: Vec<String>,
    pub notes: Vec<Note>,
    /// The requirements of the modules that the install does not hold.
    pub foreign: Vec<ForeignRequirement>,
}

/// A module that requires one the install of its own package does not hold.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ForeignRequirement {
    pub module: String,
    pub required: String,
}

/// The install of a dependency, to find out what a requirement of the package refers to.
pub struct DependencyInstall<'a> {
    pub package: &'a str,
    pub files: &'a BTreeMap<String, ModuleFile>,
    /// Whether the dependency's prefix holds the library `name`.
    pub holds_library: &'a dyn Fn(&str) -> bool,
    /// The libraries the dependency's recipe exports, which are linked with the package.
    pub exported: &'a [String],
    /// Whether the dependency is built as a shared library, which carries its private requirements.
    pub shared: bool,
}

impl DependencyInstall<'_> {
    /// The libraries of `module` and of the modules it requires that the install
    /// holds and the dependency does not export, in the order they are met.
    fn missing_libraries(&self, module: &str) -> Vec<String> {
        let mut missing = Vec::new();
        let mut seen = BTreeSet::new();
        let mut open = vec![module.to_owned()];
        while let Some(next) = open.pop() {
            if !seen.insert(next.clone()) {
                continue;
            }
            let Some(source) = self.files.get(&next) else { continue };
            let Ok(file) = PcFile::parse(&source.path, &source.text) else { continue };
            let private: &[String] = if self.shared { &[] } else { &file.libs_private };
            for link in flags::link(&file.libs).into_iter().chain(flags::link(private)) {
                let Link::Library(name) = link else { continue };
                let Some(name) = library_name(&name) else { continue };
                if (self.holds_library)(&name)
                    && !self.exported.contains(&name)
                    && !missing.contains(&name)
                {
                    missing.push(name);
                }
            }
            let hidden = if self.shared { &[][..] } else { &file.requires_private[..] };
            let required = file.requires.iter().chain(hidden);
            open.extend(required.map(|required| required.module.clone()).rev());
        }
        missing
    }
}

/// A warning for each of `foreign` that requires a module which a
/// dependency installs, and whose libraries or those of the modules it
/// requires the dependency does not export:
/// they would be missing from the link line. A requirement that no
/// dependency installs is left to the system and is not warned about.
pub fn unexported_requirements(
    foreign: &[ForeignRequirement],
    dependencies: &[DependencyInstall<'_>],
) -> Vec<Note> {
    let mut notes = Vec::new();
    for requirement in foreign {
        let found = dependencies.iter().find_map(|dependency| {
            dependency.files.get(&requirement.required).map(|file| (dependency, file))
        });
        let Some((dependency, _)) = found else { continue };
        let missing = dependency.missing_libraries(&requirement.required);
        if missing.is_empty() {
            continue;
        }
        notes.push(Note {
            verbose: false,
            text: format!(
                "module `{}` requires `{}`, which dependency `{}` installs but does not export: \
                 {} would be missing from the link line; add `{}` to `pkg-config` under \
                 [exports] of the recipe of `{}`",
                requirement.module,
                requirement.required,
                dependency.package,
                missing.iter().map(|lib| format!("`{lib}`")).collect::<Vec<_>>().join(", "),
                requirement.required,
                dependency.package,
            ),
        });
    }
    notes
}

#[derive(Debug, thiserror::Error)]
pub enum InstalledExportsError {
    #[error(
        "`{module}` under `pkg-config` in [exports] of package `{package}` is no module of its \
         install: {available}\n  \
         name a module that the project installs, or list the libraries under `libs` instead"
    )]
    NoSuchModule { module: String, package: String, available: String },
    #[error(
        "`{pattern}` under `pkg-config` in [exports] of package `{package}` matches no module \
         of its install: {available}\n  \
         write a pattern that matches a module that the project installs, or list the libraries \
         under `libs` instead"
    )]
    NoMatch { pattern: String, package: String, available: String },
    #[error("{source}\n  the file is an installed file of package `{package}`")]
    File { source: PcFileError, package: String },
}

fn available(files: &BTreeMap<String, ModuleFile>) -> String {
    if files.is_empty() {
        "the install has no .pc file in lib/pkgconfig, lib64/pkgconfig or share/pkgconfig"
            .to_owned()
    } else {
        format!("it has {}", files.keys().map(String::as_str).collect::<Vec<_>>().join(", "))
    }
}

/// The modules that `chosen` names, in the order of the entries. The modules a pattern
/// matches take its place, sorted by name, and a module that comes up again is not repeated.
/// Any order is right for linking: [`Graph::order`] puts each module before those it requires.
pub fn expand(
    package: &str,
    files: &BTreeMap<String, ModuleFile>,
    chosen: &[ModulePattern],
) -> Result<Vec<ModuleName>, InstalledExportsError> {
    let mut modules: Vec<ModuleName> = Vec::new();
    for entry in chosen {
        let found: Vec<ModuleName> = match entry {
            ModulePattern::Exact(name) if files.contains_key(name.as_str()) => vec![name.clone()],
            ModulePattern::Exact(name) => {
                return Err(InstalledExportsError::NoSuchModule {
                    module: name.to_string(),
                    package: package.to_owned(),
                    available: available(files),
                });
            }
            ModulePattern::Wildcard(_) => files
                .keys()
                .filter_map(|name| name.parse::<ModuleName>().ok())
                .filter(|name| entry.matches(name))
                .collect(),
        };
        if found.is_empty() {
            return Err(InstalledExportsError::NoMatch {
                pattern: entry.to_string(),
                package: package.to_owned(),
                available: available(files),
            });
        }
        for name in found {
            if !modules.contains(&name) {
                modules.push(name);
            }
        }
    }
    Ok(modules)
}

/// The exports of `chosen`, which must name modules of the install, with the
/// modules of the install they require. A module that the install does not
/// hold belongs to a dependency of the package, which is linked through the
/// package's own `[dependencies]`, and is skipped.
pub fn read(
    package: &str,
    install: &Install<'_>,
    chosen: &[ModulePattern],
) -> Result<InstalledExports, InstalledExportsError> {
    let mut graph = Graph::default();
    let mut notes = Vec::new();
    let mut roots = Vec::new();
    for module in expand(package, install.files, chosen)? {
        roots.push(graph.visit(package, install, module.as_str(), &mut notes)?);
    }

    let mut exports = InstalledExports::default();
    let mut items = Vec::new();
    let mut defines = BTreeSet::new();
    for index in graph.order(&roots, !install.shared) {
        let node = &graph.nodes[index];
        let (dirs, compile) = flags::compile(&node.file.cflags, &Defaults::default());
        for dir in dirs {
            match install.below(&node.file, &dir) {
                Some(relative) => push_new(&mut exports.include_dirs, relative),
                None => notes.push(left_out_prefix(&node.name, "-I", &dir, install.prefix)),
            }
        }
        for flag in compile {
            match flag.as_slice() {
                [flag] if flag == "-pthread" => push_new(&mut exports.system_libs, "pthread".to_owned()),
                [option, define] if option == "-D" => {
                    if defines.insert(define.clone()) {
                        exports.defines.push(define.clone());
                    }
                }
                [flag] if flag.starts_with("-D") && flag.len() > 2 => {
                    if defines.insert(flag[2..].to_owned()) {
                        exports.defines.push(flag[2..].to_owned());
                    }
                }
                other => notes.push(Note {
                    verbose: true,
                    text: format!(
                        "`{}` of module `{}` is not taken: only defines and include directories are",
                        other.join(" "),
                        node.name
                    ),
                }),
            }
        }
        let private: &[String] = if install.shared { &[] } else { &node.file.libs_private };
        for link in flags::link(&node.file.libs).into_iter().chain(flags::link(private)) {
            match link {
                Link::Dir(dir) => {
                    // Libraries are found in `lib/` by path, so a directory only matters for its place.
                    if install.below(&node.file, &dir).is_none() {
                        notes.push(left_out_prefix(&node.name, "-L", &dir, install.prefix));
                    }
                }
                Link::Library(name) => items.push((Item::Library(name), node.name.clone())),
                Link::FrameworkDir(dir) => notes.push(Note {
                    verbose: false,
                    text: format!(
                        "module `{}` names `-F{}`; a directory of frameworks is not passed on, \
                         so its `-framework` flags find only the frameworks of the system",
                        node.name,
                        dir.display()
                    ),
                }),
                Link::Other(item) => items.push((Item::Other(item), node.name.clone())),
            }
        }
    }
    // Each library where it last appears, so that it follows everything that needs it.
    let mut kept: Vec<(Item, String)> = Vec::new();
    for (item, module) in items.into_iter().rev() {
        if !kept.iter().any(|(known, _)| *known == item) {
            kept.push((item, module));
        }
    }
    kept.reverse();
    for (item, module) in kept {
        match item {
            Item::Library(name) => {
                let Some(name) = library_name(&name) else {
                    notes.push(Note {
                        verbose: false,
                        text: format!(
                            "`-l{name}` of module `{module}` is not taken: it does not name a \
                             library as `lib<name>.a` in the install would be"
                        ),
                    });
                    continue;
                };
                exports.asked_for.push(name.clone());
                if (install.holds_library)(&name) {
                    exports.libs.push(name);
                } else if install.provided.contains(&name) {
                    notes.push(Note {
                        verbose: true,
                        text: format!(
                            "`-l{name}` of module `{module}` is left to the dependency that \
                             provides it"
                        ),
                    });
                } else {
                    push_new(&mut exports.system_libs, name);
                }
            }
            Item::Other(LinkItem(words)) => match words.as_slice() {
                [word] if word == "-pthread" => {
                    push_new(&mut exports.system_libs, "pthread".to_owned())
                }
                [first, _] if first == "-framework" => exports.link_flags.extend(words),
                _ => notes.push(Note {
                    verbose: true,
                    text: format!(
                        "`{}` of module `{module}` is not taken: only libraries and frameworks are",
                        words.join(" ")
                    ),
                }),
            },
        }
    }
    exports.notes = notes;
    exports.foreign = graph.foreign;
    exports.foreign.sort();
    exports.foreign.dedup();
    Ok(exports)
}

fn push_new(into: &mut Vec<String>, item: String) {
    if !into.contains(&item) {
        into.push(item);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Library(String),
    Other(LinkItem),
}

/// The name of the library that `-l<argument>` asks for: `z`, or `uv` for `:libuv.a`.
fn library_name(argument: &str) -> Option<String> {
    let name = match argument.strip_prefix(':') {
        Some(file) => {
            let stem = file.strip_prefix("lib")?;
            [".a", ".so", ".dylib"].iter().find_map(|extension| stem.strip_suffix(extension))?
        }
        None => argument,
    };
    let plain = !name.is_empty()
        && !name.starts_with('-')
        && !name.contains(|c: char| c.is_whitespace() || matches!(c, '/' | '\\' | ':'))
        && !name.contains("..");
    plain.then(|| name.to_owned())
}

fn left_out_prefix(module: &str, option: &str, dir: &Path, prefix: &Path) -> Note {
    Note {
        verbose: false,
        text: format!(
            "module `{module}` names `{option}{}`, which is not below the install {}; \
             it is not passed on",
            dir.display(),
            prefix.display()
        ),
    }
}

impl Install<'_> {
    /// The path as it lies below the real prefix, written with `/`, or `None` if it does not
    /// lie below it. The file was written for the prefix it was built with, `prefix=` or
    /// `exec_prefix=`, which may be another than where the package is now: a path below that
    /// one is moved to the real one, as pkg-config's `--define-prefix` does. The check is on
    /// the path without `.` and `..`, so that `${prefix}/../x` does not lead out.
    fn below(&self, file: &PcFile, path: &Path) -> Option<String> {
        let path = normalize(path)?;
        let prefix = normalize(self.prefix)?;
        let baked = [file.prefix.as_deref(), file.variables.get("exec_prefix").map(String::as_str)];
        let relative = baked
            .into_iter()
            .flatten()
            .filter(|baked| !baked.is_empty())
            .filter_map(|baked| normalize(Path::new(baked)))
            .filter(|baked| baked.is_absolute() && baked.components().count() > 1)
            .find_map(|baked| path.strip_prefix(&baked).ok().map(Path::to_owned))
            .or_else(|| path.strip_prefix(&prefix).ok().map(Path::to_owned))?;
        let parts: Vec<String> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        Some(if parts.is_empty() { ".".to_owned() } else { parts.join("/") })
    }
}

/// The path without `.` and `..`; `None` if a `..` would leave the root of an absolute path
/// or the start of a relative one.
fn normalize(path: &Path) -> Option<PathBuf> {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                _ => return None,
            },
            other => parts.push(other),
        }
    }
    Some(parts.into_iter().collect())
}

struct Node {
    name: String,
    file: PcFile,
    requires: Vec<usize>,
    requires_private: Vec<usize>,
}

#[derive(Default)]
struct Graph {
    foreign: Vec<ForeignRequirement>,
    nodes: Vec<Node>,
    index: BTreeMap<String, usize>,
}

impl Graph {
    fn visit(
        &mut self,
        package: &str,
        install: &Install<'_>,
        module: &str,
        notes: &mut Vec<Note>,
    ) -> Result<usize, InstalledExportsError> {
        if let Some(&index) = self.index.get(module) {
            return Ok(index);
        }
        let Some(source) = install.files.get(module) else {
            return Err(InstalledExportsError::NoSuchModule {
                module: module.to_owned(),
                package: package.to_owned(),
                available: available(install.files),
            });
        };
        let file = PcFile::parse(&source.path, &source.text).map_err(|source| {
            InstalledExportsError::File { source, package: package.to_owned() }
        })?;
        let index = self.nodes.len();
        self.index.insert(module.to_owned(), index);
        let (requires, requires_private) = (file.requires.clone(), file.requires_private.clone());
        self.nodes.push(Node {
            name: module.to_owned(),
            file,
            requires: Vec::new(),
            requires_private: Vec::new(),
        });
        for (private, required) in requires
            .iter()
            .map(|required| (false, required))
            .chain(requires_private.iter().map(|required| (true, required)))
        {
            if !install.files.contains_key(&required.module) {
                self.foreign.push(ForeignRequirement {
                    module: module.to_owned(),
                    required: required.module.clone(),
                });
                notes.push(Note {
                    verbose: true,
                    text: format!(
                        "module `{module}` requires `{}`, which the install does not hold; \
                         it is left to the dependencies of the package",
                        required.module
                    ),
                });
                continue;
            }
            let child = self.visit(package, install, &required.module, notes)?;
            let node = &mut self.nodes[index];
            let edges = if private { &mut node.requires_private } else { &mut node.requires };
            if !edges.contains(&child) {
                edges.push(child);
            }
        }
        Ok(index)
    }

    /// Each module before the modules it requires, siblings in the order they were named.
    fn order(&self, roots: &[usize], private: bool) -> Vec<usize> {
        fn visit(
            graph: &Graph,
            index: usize,
            private: bool,
            seen: &mut BTreeSet<usize>,
            post: &mut Vec<usize>,
        ) {
            if !seen.insert(index) {
                return;
            }
            let node = &graph.nodes[index];
            let hidden: &[usize] = if private { &node.requires_private } else { &[] };
            for &child in node.requires.iter().chain(hidden).rev() {
                visit(graph, child, private, seen, post);
            }
            post.push(index);
        }
        let mut post = Vec::new();
        let mut seen = BTreeSet::new();
        for &root in roots.iter().rev() {
            visit(self, root, private, &mut seen, &mut post);
        }
        post.reverse();
        post
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = "/home/you/app/build/dev/deps/x-1/cmake/x/prefix";

    fn files(modules: &[(&str, &str)]) -> BTreeMap<String, ModuleFile> {
        modules
            .iter()
            .map(|(name, text)| {
                let path = PathBuf::from(format!("{REAL}/lib/pkgconfig/{name}.pc"));
                ((*name).to_owned(), ModuleFile { path, text: (*text).to_owned() })
            })
            .collect()
    }

    fn chosen(names: &[&str]) -> Vec<ModulePattern> {
        names.iter().map(|name| name.parse().unwrap()).collect()
    }

    /// Reads `names` of an install that holds the libraries `held`, and has
    /// the libraries `provided` from its dependencies.
    fn read_with(
        modules: &[(&str, &str)],
        names: &[&str],
        held: &[&str],
        provided: &[&str],
        shared: bool,
    ) -> Result<InstalledExports, InstalledExportsError> {
        let held: BTreeSet<String> = held.iter().map(|lib| (*lib).to_owned()).collect();
        let provided: BTreeSet<String> = provided.iter().map(|lib| (*lib).to_owned()).collect();
        let holds = |name: &str| held.contains(name);
        let files = files(modules);
        let install = Install {
            prefix: Path::new(REAL),
            files: &files,
            holds_library: &holds,
            provided: &provided,
            shared,
        };
        read("x", &install, &chosen(names))
    }

    fn text(exports: &InstalledExports) -> Vec<&str> {
        exports.notes.iter().map(|note| note.text.as_str()).collect()
    }

    /// spdlog 1.17, built with `SPDLOG_FMT_EXTERNAL=ON`, as it installs where the build ran.
    const SPDLOG: &str = "prefix=/build/prefix\nexec_prefix=${prefix}\n\
        includedir=/build/prefix/include\nlibdir=/build/prefix/lib\n\n\
        Name: libspdlog\nDescription: Fast C++ logging library.\n\
        URL: https://github.com/gabime/spdlog\nVersion: 1.17.0\n\
        CFlags: -I${includedir} -DSPDLOG_COMPILED_LIB -DSPDLOG_FMT_EXTERNAL\n\
        Libs: -L${libdir} -lspdlog -pthread\nRequires: fmt >= 9.1.0\n";

    #[test]
    fn spdlog_gives_its_defines_and_threads_and_leaves_fmt_to_its_dependency() {
        let exports =
            read_with(&[("spdlog", SPDLOG)], &["spdlog"], &["spdlog"], &[], false).unwrap();
        assert_eq!(exports.libs, ["spdlog"]);
        assert_eq!(exports.defines, ["SPDLOG_COMPILED_LIB", "SPDLOG_FMT_EXTERNAL"]);
        assert_eq!(exports.system_libs, ["pthread"]);
        assert_eq!(exports.include_dirs, ["include"]);
        assert_eq!(
            text(&exports),
            ["module `spdlog` requires `fmt`, which the install does not hold; \
              it is left to the dependencies of the package"]
        );
        assert!(exports.notes.iter().all(|note| note.verbose));
    }

    /// The `libpng16.pc` and `zlib.pc` of the trial.
    const PNG: &str = "prefix=/b/prefix\nexec_prefix=/b/prefix\nlibdir=/b/prefix/lib\n\
        includedir=/b/prefix/include/libpng16\n\nName: libpng\n\
        Description: Loads and saves PNG files\nVersion: 1.6.59\nRequires.private: zlib\n\
        Libs: -L${libdir} -lpng16\nLibs.private: -lz -lm\nCflags: -I${includedir}\n";
    const ZLIB: &str = "prefix=/b/prefix\nexec_prefix=${prefix}\nlibdir=${exec_prefix}/lib\n\
        sharedlibdir=${libdir}\nincludedir=${prefix}/include\n\nName: zlib\nVersion: 1.4\n\n\
        Requires:\nLibs: -L${libdir} -L${sharedlibdir} -lz\nCflags: -I${includedir}\n";

    #[test]
    fn a_private_library_that_a_dependency_provides_is_no_system_library_but_m_is() {
        let exports =
            read_with(&[("libpng16", PNG)], &["libpng16"], &["png16"], &["z"], false).unwrap();
        assert_eq!(exports.libs, ["png16"]);
        assert_eq!(exports.system_libs, ["m"]);
        assert_eq!(exports.include_dirs, ["include/libpng16"]);
        let without =
            read_with(&[("libpng16", PNG)], &["libpng16"], &["png16"], &[], false).unwrap();
        assert_eq!(without.system_libs, ["z", "m"]);
    }

    #[test]
    fn a_shared_package_carries_its_private_libraries_and_requirements_itself() {
        let exports =
            read_with(&[("libpng16", PNG)], &["libpng16"], &["png16"], &[], true).unwrap();
        assert_eq!(exports.libs, ["png16"]);
        assert!(exports.system_libs.is_empty());
    }

    /// Two modules of one install that both need `base`, which comes after both.
    const BASE: &str =
        "prefix=/b\nName: base\nVersion: 1\nLibs: -L/b/lib -lbase -lm\nCflags: -I/b/include\n";
    const LEFT: &str =
        "prefix=/b\nName: left\nVersion: 1\nRequires: base = 1\nLibs: -L/b/lib -lleft\n";
    const RIGHT: &str = "prefix=/b\nName: right\nVersion: 1\nRequires: base >= 1\nRequires.private: leaf\n\
         Libs: -L/b/lib -lright\nCflags: -I/b/include -DRIGHT_ON -D RIGHT_TWO=2\n";
    const LEAF: &str = "prefix=/b\nName: leaf\nVersion: 1\nLibs: -L/b/lib -lleaf -lbase\n";

    #[test]
    fn a_library_needed_by_two_modules_comes_after_both() {
        let modules = [("base", BASE), ("left", LEFT), ("right", RIGHT), ("leaf", LEAF)];
        let held = ["base", "left", "right", "leaf"];
        let exports = read_with(&modules, &["left", "right"], &held, &[], false).unwrap();
        assert_eq!(exports.libs, ["left", "right", "leaf", "base"]);
        assert_eq!(exports.defines, ["RIGHT_ON", "RIGHT_TWO=2"]);
        assert_eq!(exports.system_libs, ["m"]);
        let reversed = read_with(&modules, &["right", "left"], &held, &[], false).unwrap();
        assert_eq!(reversed.libs, ["right", "leaf", "left", "base"]);
        let shared = read_with(&modules, &["left", "right"], &held, &[], true).unwrap();
        assert_eq!(shared.libs, ["left", "right", "base"]);
    }

    #[test]
    fn a_module_that_is_in_no_prefix_is_an_error_that_lists_the_modules_there_are() {
        let modules = [("spdlog", SPDLOG), ("abc", "Name: abc\n")];
        let error = read_with(&modules, &["spdlg"], &[], &[], false).unwrap_err().to_string();
        assert_eq!(
            error,
            "`spdlg` under `pkg-config` in [exports] of package `x` is no module of its install: \
             it has abc, spdlog\n  name a module that the project installs, \
             or list the libraries under `libs` instead"
        );
        let none = read_with(&[], &["a"], &[], &[], false).unwrap_err().to_string();
        assert!(none.contains("the install has no .pc file in lib/pkgconfig"), "{none}");
    }

    #[test]
    fn paths_that_lead_out_of_the_install_are_dropped_with_a_note_and_never_passed_on() {
        let pc = format!(
            "prefix=/baked\nName: m\nVersion: 1\nCflags: -I/usr/include/m -I{REAL}/include \
             -I${{prefix}}/../etc -I${{prefix}}/include/m -Irelative\n\
             Libs: -L/usr/lib -L${{prefix}}/lib -lm2\n"
        );
        let exports = read_with(&[("m", &pc)], &["m"], &["m2"], &[], false).unwrap();
        assert_eq!(exports.include_dirs, ["include", "include/m"]);
        assert_eq!(exports.libs, ["m2"]);
        let notes = text(&exports);
        assert_eq!(notes.len(), 4, "{notes:?}");
        for dir in ["-I/usr/include/m", "-I/baked/../etc", "-Irelative", "-L/usr/lib"] {
            let line = notes.iter().find(|note| note.contains(dir));
            let line = line.unwrap_or_else(|| panic!("{dir}: {notes:?}"));
            assert!(
                line.ends_with(&format!("is not below the install {REAL}; it is not passed on"))
            );
        }
        assert!(exports.notes.iter().all(|note| !note.verbose));
    }

    #[test]
    fn a_prefix_baked_in_elsewhere_is_replaced_by_where_the_package_is() {
        let pc = "prefix=/baked/prefix\nexec_prefix=${prefix}\nlibdir=${exec_prefix}/lib64\n\
                  includedir=${prefix}/include\nName: m\nVersion: 1\n\
                  Cflags: -I${includedir} -I${prefix}/include/sub\nLibs: -L${libdir} -lm2\n";
        let exports = read_with(&[("m", pc)], &["m"], &["m2"], &[], false).unwrap();
        assert_eq!(exports.include_dirs, ["include", "include/sub"]);
        assert!(exports.notes.is_empty(), "{:?}", exports.notes);
    }

    #[test]
    fn a_file_that_finds_its_prefix_from_where_it_lies_stays_in_the_install() {
        let pc = "prefix=${pcfiledir}/../..\nincludedir=${prefix}/include\nName: m\nVersion: 1\n\
                  Cflags: -I${includedir}\nLibs: -L${prefix}/lib -lm2\n";
        let exports = read_with(&[("m", pc)], &["m"], &["m2"], &[], false).unwrap();
        assert_eq!(exports.include_dirs, ["include"]);
        assert!(exports.notes.is_empty(), "{:?}", exports.notes);
    }

    #[test]
    fn libuv_static_names_its_archive_as_a_file() {
        let pc = "prefix=/b\nlibdir=/b/lib\nName: libuv-static\nVersion: 1.53.0\n\
                  Libs: -L${libdir} -l:libuv.a -lpthread -ldl -lrt\nCflags: -I/b/include\n";
        let exports =
            read_with(&[("libuv-static", pc)], &["libuv-static"], &["uv"], &[], false).unwrap();
        assert_eq!(exports.libs, ["uv"]);
        assert_eq!(exports.system_libs, ["pthread", "dl", "rt"]);
    }

    #[test]
    fn frameworks_are_kept_and_other_flags_are_named_under_v() {
        let pc = "prefix=/b\nName: m\nVersion: 1\nCflags: -I/b/include -fopenmp -std=c++17\n\
                  Libs: -L/b/lib -lm2 -framework Cocoa -Wl,--as-needed\n";
        let exports = read_with(&[("m", pc)], &["m"], &["m2"], &[], false).unwrap();
        assert_eq!(exports.link_flags, ["-framework", "Cocoa"]);
        assert_eq!(
            text(&exports),
            [
                "`-fopenmp` of module `m` is not taken: only defines and include directories are",
                "`-Wl,--as-needed` of module `m` is not taken: only libraries and frameworks are"
            ]
        );
        assert!(exports.notes.iter().all(|note| note.verbose));
    }

    #[test]
    fn a_directory_of_frameworks_is_not_passed_on_and_said_so() {
        let pc = "prefix=/b\nName: m\nVersion: 1\nLibs: -F/b/lib -framework Mine\n";
        let exports = read_with(&[("m", pc)], &["m"], &[], &[], false).unwrap();
        assert_eq!(exports.link_flags, ["-framework", "Mine"]);
        assert_eq!(
            text(&exports),
            ["module `m` names `-F/b/lib`; a directory of frameworks is not passed on, \
              so its `-framework` flags find only the frameworks of the system"]
        );
        assert!(exports.notes.iter().all(|note| !note.verbose));
    }

    #[test]
    fn a_file_that_cannot_be_read_names_itself() {
        let error = read_with(&[("m", "Libs -lz\n")], &["m"], &[], &[], false).unwrap_err();
        assert!(error.to_string().contains("/lib/pkgconfig/m.pc, line 1"), "{error}");
    }

    #[test]
    fn modules_that_require_each_other_are_read_once() {
        let a = "prefix=/b\nName: a\nVersion: 1\nRequires: b\nLibs: -la\n";
        let b = "prefix=/b\nName: b\nVersion: 1\nRequires: a\nLibs: -lb\n";
        let exports = read_with(&[("a", a), ("b", b)], &["a"], &["a", "b"], &[], false).unwrap();
        assert_eq!(exports.libs.len(), 2);
    }

    #[test]
    fn zlib_gives_one_library() {
        let exports = read_with(&[("zlib", ZLIB)], &["zlib"], &["z"], &[], false).unwrap();
        assert_eq!(exports.libs, ["z"]);
        assert_eq!(exports.include_dirs, ["include"]);
    }

    const ABSEIL_LOG: &str = "prefix=/b\nName: absl_log\nVersion: 1\nRequires: absl_strings\n\
        Libs: -L/b/lib -labsl_log_internal -labsl_log_sink\n";

    #[test]
    fn a_requirement_that_the_install_does_not_hold_is_remembered_once() {
        let re2 = "prefix=/b\nName: re2\nVersion: 1\nRequires: absl_log, absl_strings\n\
                   Requires.private: absl_log\nLibs: -lre2\n";
        let exports = read_with(&[("re2", re2)], &["re2"], &["re2"], &[], false).unwrap();
        let foreign: Vec<(&str, &str)> =
            exports.foreign.iter().map(|f| (f.module.as_str(), f.required.as_str())).collect();
        assert_eq!(foreign, [("re2", "absl_log"), ("re2", "absl_strings")]);
    }

    fn dependency_warnings(exported: &[&str], dependency_holds: &[&str]) -> Vec<String> {
        let foreign = [
            ForeignRequirement { module: "re2".to_owned(), required: "absl_log".to_owned() },
            ForeignRequirement { module: "re2".to_owned(), required: "unknown".to_owned() },
        ];
        let files = files(&[("absl_log", ABSEIL_LOG)]);
        let held: BTreeSet<String> = dependency_holds.iter().map(|lib| (*lib).to_owned()).collect();
        let holds = |name: &str| held.contains(name);
        let exported: Vec<String> = exported.iter().map(|lib| (*lib).to_owned()).collect();
        let install = DependencyInstall {
            package: "abseil",
            files: &files,
            holds_library: &holds,
            exported: &exported,
            shared: false,
        };
        unexported_requirements(&foreign, &[install]).into_iter().map(|note| note.text).collect()
    }

    #[test]
    fn a_module_of_a_dependency_whose_libraries_it_does_not_export_is_warned_about() {
        let held = ["absl_log_internal", "absl_log_sink"];
        let warnings = dependency_warnings(&["absl_log_internal"], &held);
        assert_eq!(
            warnings,
            ["module `re2` requires `absl_log`, which dependency `abseil` installs but does not \
              export: `absl_log_sink` would be missing from the link line; add `absl_log` to \
              `pkg-config` under [exports] of the recipe of `abseil`"]
        );
    }

    #[test]
    fn nothing_is_said_when_the_libraries_are_exported_or_no_dependency_installs_the_module() {
        let held = ["absl_log_internal", "absl_log_sink"];
        assert!(dependency_warnings(&held, &held).is_empty());
        assert!(dependency_warnings(&[], &[]).is_empty(), "a module without libraries of its own");
    }

    #[test]
    fn the_libraries_of_the_modules_a_required_module_requires_count_too() {
        let wrapper = "prefix=/b\nName: absl_absl_log\nVersion: 1\nRequires: absl_log\nLibs:\n";
        let files = files(&[("absl_absl_log", wrapper), ("absl_log", ABSEIL_LOG)]);
        let held: BTreeSet<String> =
            ["absl_log_internal", "absl_log_sink"].iter().map(|lib| (*lib).to_owned()).collect();
        let holds = |name: &str| held.contains(name);
        let foreign =
            [ForeignRequirement { module: "re2".to_owned(), required: "absl_absl_log".to_owned() }];
        let exported = ["absl_log_sink".to_owned()];
        let install = |shared| DependencyInstall {
            package: "abseil",
            files: &files,
            holds_library: &holds,
            exported: &exported,
            shared,
        };
        let warnings = unexported_requirements(&foreign, &[install(false)]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].text.contains("`absl_log_internal` would be missing"), "{warnings:?}");
        assert!(!warnings[0].text.contains("absl_log_sink`"), "{warnings:?}");
    }

    /// Alphabetically `a-base` comes first, but `b-top` needs it, so it must be linked after `b-top`.
    const A_BASE: &str = "prefix=/b\nName: a-base\nVersion: 1\nLibs: -L/b/lib -la-base\n";
    const B_TOP: &str =
        "prefix=/b\nName: b-top\nVersion: 1\nRequires: a-base\nLibs: -L/b/lib -lb-top\n";
    const C_PLAIN: &str = "prefix=/b\nName: c-plain\nVersion: 1\nLibs: -L/b/lib -lc-plain\n";

    fn family() -> [(&'static str, &'static str); 3] {
        [("a-base", A_BASE), ("b-top", B_TOP), ("c-plain", C_PLAIN)]
    }

    fn expanded(entries: &[&str]) -> Result<Vec<String>, InstalledExportsError> {
        let patterns = chosen(entries);
        let modules = expand("x", &files(&family()), &patterns)?;
        Ok(modules.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn the_matches_of_a_pattern_take_its_place_sorted_and_a_module_comes_up_once() {
        assert_eq!(expanded(&["*"]).unwrap(), ["a-base", "b-top", "c-plain"]);
        assert_eq!(expanded(&["c-plain", "*-*"]).unwrap(), ["c-plain", "a-base", "b-top"]);
        assert_eq!(expanded(&["b-top", "a-*", "b-*", "b-top"]).unwrap(), ["b-top", "a-base"]);
        assert_eq!(expanded(&["c*", "a-base"]).unwrap(), ["c-plain", "a-base"]);
        assert_eq!(expanded(&["*", "*"]).unwrap().len(), 3);
    }

    #[test]
    fn a_pattern_without_a_match_and_an_unknown_name_are_errors_that_list_the_modules() {
        let error = expanded(&["a-base", "zz*"]).unwrap_err().to_string();
        assert_eq!(
            error,
            "`zz*` under `pkg-config` in [exports] of package `x` matches no module of its \
             install: it has a-base, b-top, c-plain\n  write a pattern that matches a module \
             that the project installs, or list the libraries under `libs` instead"
        );
        let error = expanded(&["nope"]).unwrap_err().to_string();
        assert!(error.contains("`nope` under `pkg-config`") && error.contains("is no module"));
        let empty = expand("x", &BTreeMap::new(), &chosen(&["*"])).unwrap_err().to_string();
        assert!(empty.contains("the install has no .pc file in lib/pkgconfig"), "{empty}");
    }

    #[test]
    fn the_order_of_the_matches_cannot_break_the_link_order() {
        let held = ["a-base", "b-top", "c-plain"];
        let all = read_with(&family(), &["*"], &held, &[], false).unwrap();
        assert_eq!(expanded(&["*"]).unwrap(), ["a-base", "b-top", "c-plain"]);
        assert_eq!(all.libs, ["b-top", "a-base", "c-plain"]);
        let reversed = read_with(&family(), &["c*", "b*", "a*"], &held, &[], false).unwrap();
        assert_eq!(reversed.libs, ["c-plain", "b-top", "a-base"]);
        let family_only = read_with(&family(), &["*-base", "b*"], &held, &[], false).unwrap();
        assert_eq!(family_only.libs, ["b-top", "a-base"]);
    }

    #[test]
    fn a_dependency_that_exports_every_module_leaves_nothing_to_warn_about() {
        let modules =
            [("absl_log", ABSEIL_LOG), ("absl_strings", "Name: s\nLibs: -labsl_strings\n")];
        let held = ["absl_log_internal", "absl_log_sink", "absl_strings"];
        let exports = read_with(&modules, &["*"], &held, &[], false).unwrap();
        assert_eq!(exports.libs, ["absl_log_internal", "absl_log_sink", "absl_strings"]);
        let exported: Vec<&str> = exports.libs.iter().map(String::as_str).collect();
        assert!(dependency_warnings(&exported, &held).is_empty());
        let family = read_with(&modules, &["absl_s*"], &held, &[], false).unwrap();
        let exported: Vec<&str> = family.libs.iter().map(String::as_str).collect();
        assert_eq!(dependency_warnings(&exported, &held).len(), 1);
    }
}
