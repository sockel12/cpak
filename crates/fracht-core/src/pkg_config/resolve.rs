//! From the `[system-dependencies]` of a package to its flags: finds the
//! modules, follows their `Requires:` and orders what they link.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::file::{PcFile, lenient_version};
use super::flags::{self, Link, LinkItem, SystemFlags, push_new};
use super::search::{Defaults, SEARCH_PATH_VARIABLE};
use super::{ModuleName, SystemDependency};
use crate::name::PackageName;
use crate::version::VersionReq;

/// What fracht needs to know of the machine's files.
pub trait Machine {
    /// The text of the file, `None` if there is none; `Err` says why it cannot be read.
    fn read(&mut self, path: &Path) -> Result<Option<String>, String>;
    fn is_file(&mut self, path: &Path) -> bool;
}

/// A module that provides a system dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The key under `[system-dependencies]`.
    pub key: ModuleName,
    /// The module found, the key or one of its alternatives.
    pub module: String,
    pub version: Option<String>,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    /// In the order of the keys.
    pub found: Vec<Found>,
    pub flags: SystemFlags,
}

#[derive(Debug, thiserror::Error)]
pub enum SystemDependencyError {
    #[error(
        "system dependency `{key}` of package `{package}` was not found\n  \
         looked for {files} in:\n{searched}  \
         install the development package of the library, which has {first}, \
         or add the directory of {first} to {SEARCH_PATH_VARIABLE}"
    )]
    NotFound {
        key: ModuleName,
        package: PackageName,
        files: String,
        first: String,
        searched: String,
    },
    #[error(
        "system dependency `{key}` of package `{package}` needs version {req}, but {} has {found}\n  \
         install a version that fits and add the directory of its .pc file to {SEARCH_PATH_VARIABLE}, \
         or change the requirement under [system-dependencies]",
        path.display()
    )]
    Version { key: ModuleName, package: PackageName, req: VersionReq, path: PathBuf, found: String },
    #[error(
        "`{module}` was not found, which system dependency `{key}` of package `{package}` \
         requires: {chain}\n  \
         looked for {module}.pc in:\n{searched}  \
         install the development package that has {module}.pc, \
         or add its directory to {SEARCH_PATH_VARIABLE}"
    )]
    Required {
        module: String,
        key: ModuleName,
        package: PackageName,
        chain: String,
        searched: String,
    },
    #[error(
        "system dependency `{key}` of package `{package}` requires `{module} {constraint}`: {chain}\n  \
         but {} has {found}; install a version of {module} that fits, \
         or add the directory of its .pc file to {SEARCH_PATH_VARIABLE}",
        path.display()
    )]
    RequiredVersion {
        module: String,
        constraint: String,
        key: ModuleName,
        package: PackageName,
        chain: String,
        path: PathBuf,
        found: String,
    },
    #[error(
        "the .pc files of system dependency `{key}` of package `{package}` require each other \
         in a circle: {chain}\n  correct the `Requires:` lines of these files"
    )]
    Cycle { key: ModuleName, package: PackageName, chain: String },
    #[error(
        "{source}\n  the file was read for system dependency `{key}` of package `{package}`; \
         correct the file, or take its directory out of {SEARCH_PATH_VARIABLE}"
    )]
    File { source: super::PcFileError, key: ModuleName, package: PackageName },
    #[error(
        "cannot read {}: {reason}\n  \
         it was read for system dependency `{key}` of package `{package}`",
        path.display()
    )]
    Unreadable { path: PathBuf, reason: String, key: ModuleName, package: PackageName },
}

/// Finds and reads `.pc` files, each once.
pub struct Finder<M> {
    machine: M,
    search: Vec<PathBuf>,
    defaults: Defaults,
    files: BTreeMap<String, Option<Rc<PcFile>>>,
}

/// Who asked, for the messages.
struct Asker<'a> {
    key: &'a ModuleName,
    package: &'a PackageName,
}

enum Problem {
    File(super::PcFileError),
    Unreadable(PathBuf, String),
}

impl Asker<'_> {
    fn error(&self, problem: Problem) -> SystemDependencyError {
        let (key, package) = (self.key.clone(), self.package.clone());
        match problem {
            Problem::File(source) => SystemDependencyError::File { source, key, package },
            Problem::Unreadable(path, reason) => {
                SystemDependencyError::Unreadable { path, reason, key, package }
            }
        }
    }
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    index: BTreeMap<String, usize>,
}

struct Node {
    file: Rc<PcFile>,
    requires: Vec<usize>,
    requires_private: Vec<usize>,
}

/// Where the linker finds a library given as `-l`.
enum LibraryFile {
    Shared(PathBuf),
    Static(PathBuf),
}

impl<M: Machine> Finder<M> {
    pub fn new(machine: M, search: Vec<PathBuf>, defaults: Defaults) -> Self {
        Self { machine, search, defaults, files: BTreeMap::new() }
    }

    pub fn search(&self) -> &[PathBuf] {
        &self.search
    }

    fn searched(&self) -> String {
        if self.search.is_empty() {
            return "    no directory at all\n".to_owned();
        }
        self.search.iter().map(|dir| format!("    {}\n", dir.display())).collect()
    }

    fn find(&mut self, module: &str) -> Result<Option<Rc<PcFile>>, Problem> {
        if let Some(known) = self.files.get(module) {
            return Ok(known.clone());
        }
        let mut found = None;
        for dir in &self.search {
            let path = dir.join(format!("{module}.pc"));
            match self.machine.read(&path) {
                Ok(Some(text)) => {
                    found = Some(Rc::new(PcFile::parse(&path, &text).map_err(Problem::File)?));
                    break;
                }
                Ok(None) => {}
                Err(reason) => return Err(Problem::Unreadable(path, reason)),
            }
        }
        self.files.insert(module.to_owned(), found.clone());
        Ok(found)
    }

    /// The module that provides one system dependency, checked as a build
    /// would check it, `Requires:` included.
    pub fn check(
        &mut self,
        package: &PackageName,
        key: &ModuleName,
        dependency: &SystemDependency,
    ) -> Result<Found, SystemDependencyError> {
        let wanted = BTreeMap::from([(key.clone(), dependency.clone())]);
        let resolved = self.resolve(package, &wanted, false)?;
        resolved.found.into_iter().next().ok_or_else(|| SystemDependencyError::NotFound {
            key: key.clone(),
            package: package.clone(),
            files: key.file_name(),
            first: key.file_name(),
            searched: self.searched(),
        })
    }

    /// The file of the module that provides one system dependency, found and
    /// checked as [`Finder::check`] does, to read its variables.
    pub fn file(
        &mut self,
        package: &PackageName,
        key: &ModuleName,
        dependency: &SystemDependency,
    ) -> Result<PcFile, SystemDependencyError> {
        let found = self.check(package, key, dependency)?;
        let file = self.files.get(&found.module).cloned().flatten();
        Ok(file.map_or_else(
            || PcFile { path: found.path, ..PcFile::default() },
            |file| (*file).clone(),
        ))
    }

    /// The flags of the system dependencies of `package`. If `link_static`,
    /// the program is linked with `-static`, and every module needs its private libraries.
    pub fn resolve(
        &mut self,
        package: &PackageName,
        wanted: &BTreeMap<ModuleName, SystemDependency>,
        link_static: bool,
    ) -> Result<Resolved, SystemDependencyError> {
        let mut graph = Graph::default();
        let mut roots = Vec::new();
        let mut found = Vec::new();
        for (key, dependency) in wanted {
            let asker = Asker { key, package };
            let candidates = dependency.candidates(key);
            let mut provided = None;
            for candidate in &candidates {
                if let Some(file) = self.find(candidate.as_str()).map_err(|p| asker.error(p))? {
                    provided = Some((candidate.as_str(), file));
                    break;
                }
            }
            let Some((module, file)) = provided else {
                let files: Vec<String> = candidates.iter().map(|name| name.file_name()).collect();
                return Err(SystemDependencyError::NotFound {
                    key: key.clone(),
                    package: package.clone(),
                    files: files.join(" or "),
                    first: files.first().cloned().unwrap_or_default(),
                    searched: self.searched(),
                });
            };
            let satisfied = match file.version.as_deref().and_then(lenient_version) {
                Some(version) => dependency.version.matches(&version),
                None => dependency.version == VersionReq::STAR,
            };
            if !satisfied {
                return Err(SystemDependencyError::Version {
                    key: key.clone(),
                    package: package.clone(),
                    req: dependency.version.clone(),
                    path: file.path.clone(),
                    found: described(file.version.as_deref()),
                });
            }
            found.push(Found {
                key: key.clone(),
                module: module.to_owned(),
                version: file.version.clone(),
                path: file.path.clone(),
            });
            roots.push(self.visit(&mut graph, module, file, &asker, &mut Vec::new())?);
        }
        Ok(self.flags(&graph, &roots, found, link_static))
    }

    fn visit(
        &mut self,
        graph: &mut Graph,
        module: &str,
        file: Rc<PcFile>,
        asker: &Asker<'_>,
        path: &mut Vec<String>,
    ) -> Result<usize, SystemDependencyError> {
        if let Some(&index) = graph.index.get(module) {
            if let Some(start) = path.iter().position(|on_path| on_path == module) {
                let mut circle = path[start..].to_vec();
                circle.push(module.to_owned());
                return Err(SystemDependencyError::Cycle {
                    key: asker.key.clone(),
                    package: asker.package.clone(),
                    chain: circle.join(" -> "),
                });
            }
            return Ok(index);
        }
        let index = graph.nodes.len();
        graph.index.insert(module.to_owned(), index);
        graph.nodes.push(Node {
            file: file.clone(),
            requires: Vec::new(),
            requires_private: Vec::new(),
        });
        path.push(module.to_owned());
        let public = file.requires.iter().map(|required| (false, required));
        for (private, required) in public.chain(file.requires_private.iter().map(|r| (true, r))) {
            let chain = || {
                format!(
                    "{} -> {} (named in {})",
                    path.join(" -> "),
                    required.module,
                    file.path.display()
                )
            };
            let Some(child) = self.find(&required.module).map_err(|p| asker.error(p))? else {
                return Err(SystemDependencyError::Required {
                    module: required.module.clone(),
                    key: asker.key.clone(),
                    package: asker.package.clone(),
                    chain: chain(),
                    searched: self.searched(),
                });
            };
            if let Some(constraint) = &required.constraint
                && !constraint.allows(child.version.as_deref())
            {
                return Err(SystemDependencyError::RequiredVersion {
                    module: required.module.clone(),
                    constraint: constraint.to_string(),
                    key: asker.key.clone(),
                    package: asker.package.clone(),
                    chain: chain(),
                    path: child.path.clone(),
                    found: described(child.version.as_deref()),
                });
            }
            let child = self.visit(graph, &required.module, child, asker, path)?;
            let node = &mut graph.nodes[index];
            let edges = if private { &mut node.requires_private } else { &mut node.requires };
            if !edges.contains(&child) {
                edges.push(child);
            }
        }
        path.pop();
        Ok(index)
    }

    fn library(&mut self, dirs: &[PathBuf], name: &str, link_static: bool) -> Option<LibraryFile> {
        let shared = self.defaults.shared_files(name);
        let archive = self.defaults.static_file(name);
        let lib_dirs = self.defaults.lib_dirs.clone();
        for dir in dirs.iter().chain(&lib_dirs) {
            let shared =
                shared.iter().map(|file| dir.join(file)).find(|path| self.machine.is_file(path));
            let archive = Some(dir.join(&archive)).filter(|path| self.machine.is_file(path));
            match (shared, archive) {
                (Some(_), Some(archive)) if link_static => {
                    return Some(LibraryFile::Static(archive));
                }
                (Some(shared), _) => return Some(LibraryFile::Shared(shared)),
                (None, Some(archive)) => return Some(LibraryFile::Static(archive)),
                (None, None) => {}
            }
        }
        None
    }

    fn flags(
        &mut self,
        graph: &Graph,
        roots: &[usize],
        found: Vec<Found>,
        link_static: bool,
    ) -> Resolved {
        let links: Vec<(Vec<Link>, Vec<Link>)> = graph
            .nodes
            .iter()
            .map(|node| (flags::link(&node.file.libs), flags::link(&node.file.libs_private)))
            .collect();
        let framework_dirs_of = |(public, private): &(Vec<Link>, Vec<Link>)| -> Vec<PathBuf> {
            public
                .iter()
                .chain(private)
                .filter_map(|link| match link {
                    Link::FrameworkDir(dir) => Some(dir.clone()),
                    _ => None,
                })
                .collect()
        };
        let dirs_of = |(public, private): &(Vec<Link>, Vec<Link>)| -> Vec<PathBuf> {
            public
                .iter()
                .chain(private)
                .filter_map(|link| match link {
                    Link::Dir(dir) => Some(dir.clone()),
                    _ => None,
                })
                .collect()
        };
        // A module needs its private libraries and modules where its library
        // is linked statically: in a static program, or where only an archive is there.
        let mut needs_private = Vec::new();
        for link in &links {
            let dirs = dirs_of(link);
            let only_archive = link.0.iter().any(|link| match link {
                Link::Library(name) => {
                    matches!(self.library(&dirs, name, link_static), Some(LibraryFile::Static(_)))
                }
                _ => false,
            });
            needs_private.push(link_static || only_archive);
        }

        let mut resolved = Resolved { found, ..Resolved::default() };
        let mut compile = Vec::new();
        for index in order(graph, roots, |_| true) {
            let file = &graph.nodes[index].file;
            let (dirs, flags) = flags::compile(&file.cflags, &self.defaults);
            push_new(&mut resolved.flags.include_dirs, &dirs);
            push_new(&mut compile, &flags);
            if let Some(dir) = file.path.parent() {
                push_new(&mut resolved.flags.pc_dirs, &[dir.to_owned()]);
            }
            push_new(&mut resolved.flags.prefixes, &prefix(file).into_iter().collect::<Vec<_>>());
        }
        resolved.flags.compile = compile.into_iter().flatten().collect();

        let mut items = Vec::new();
        let flags = &mut resolved.flags;
        for index in order(graph, roots, |index| needs_private[index]) {
            let link = &links[index];
            let dirs = dirs_of(link);
            let framework_dirs = framework_dirs_of(link);
            let private = if needs_private[index] { link.1.as_slice() } else { &[] };
            for entry in link.0.iter().chain(private) {
                match entry {
                    Link::Dir(dir) => {
                        if !self.defaults.is_lib_dir(dir) {
                            push_new(&mut flags.link_dirs, std::slice::from_ref(dir));
                        }
                    }
                    Link::FrameworkDir(dir) => {
                        items.push(LinkItem(vec![format!("-F{}", dir.display())]));
                    }
                    Link::Library(name) => {
                        items.push(LinkItem(vec![format!("-l{name}")]));
                        match self.library(&dirs, name, link_static) {
                            Some(LibraryFile::Shared(path)) => {
                                self.run_path(&mut flags.run_paths, &path);
                                push_new(&mut flags.libraries, &[path]);
                            }
                            Some(LibraryFile::Static(path)) => {
                                push_new(&mut flags.libraries, &[path])
                            }
                            None => {}
                        }
                    }
                    Link::Other(item) => {
                        if let [option, name] = item.0.as_slice()
                            && option == "-framework"
                        {
                            self.framework_run_path(&mut flags.run_paths, &framework_dirs, name);
                        }
                        if let [word] = item.0.as_slice()
                            && !word.starts_with('-')
                        {
                            let path = PathBuf::from(word);
                            if self.machine.is_file(&path) {
                                push_new(&mut flags.libraries, std::slice::from_ref(&path));
                            }
                            let file_name =
                                path.file_name().map(|name| name.to_string_lossy().into_owned());
                            if file_name.is_some_and(|name| self.defaults.is_shared_file(&name)) {
                                self.run_path(&mut flags.run_paths, &path);
                            }
                        }
                        items.push(item.clone());
                    }
                }
            }
        }
        flags.link = flags::last_places(items);
        if link_static {
            flags.run_paths.clear();
        }
        resolved
    }

    /// The first of `dirs` that holds `<name>.framework`, as the linker
    /// finds it, unless it is a directory of the system's.
    fn framework_run_path(&mut self, run_paths: &mut Vec<PathBuf>, dirs: &[PathBuf], name: &str) {
        let binary = format!("{name}.framework/{name}");
        let found = dirs.iter().find(|dir| self.machine.is_file(&dir.join(&binary)));
        if let Some(dir) = found.filter(|dir| !flags::is_default_framework_dir(dir)) {
            push_new(run_paths, std::slice::from_ref(dir));
        }
    }

    fn run_path(&self, run_paths: &mut Vec<PathBuf>, library: &Path) {
        if let Some(dir) = library.parent()
            && !self.defaults.is_lib_dir(dir)
        {
            push_new(run_paths, &[dir.to_owned()]);
        }
    }
}

/// Each module before the modules it requires, siblings in the order they
/// are named. `private` says whether a module's `Requires.private` count.
fn order(graph: &Graph, roots: &[usize], private: impl Fn(usize) -> bool) -> Vec<usize> {
    fn visit(
        graph: &Graph,
        index: usize,
        private: &dyn Fn(usize) -> bool,
        seen: &mut BTreeSet<usize>,
        post: &mut Vec<usize>,
    ) {
        if !seen.insert(index) {
            return;
        }
        let node = &graph.nodes[index];
        let hidden: &[usize] = if private(index) { &node.requires_private } else { &[] };
        for &child in node.requires.iter().chain(hidden).rev() {
            visit(graph, child, private, seen, post);
        }
        post.push(index);
    }
    let mut post = Vec::new();
    let mut seen = BTreeSet::new();
    for &root in roots.iter().rev() {
        visit(graph, root, &private, &mut seen, &mut post);
    }
    post.reverse();
    post
}

/// The `prefix` of the file, or else the directory that holds its `lib/pkgconfig`.
fn prefix(file: &PcFile) -> Option<PathBuf> {
    if let Some(prefix) = file.prefix.as_ref().filter(|prefix| !prefix.is_empty()) {
        return Some(PathBuf::from(prefix));
    }
    let dir = file.path.parent()?;
    if dir.file_name()? != "pkgconfig" {
        return None;
    }
    let lib = dir.parent()?;
    let named = lib.file_name()?.to_string_lossy();
    ["lib", "lib64", "share"]
        .contains(&named.as_ref())
        .then(|| lib.parent())
        .flatten()
        .map(Path::to_owned)
}

fn described(version: Option<&str>) -> String {
    match version {
        Some(version) if lenient_version(version).is_some() => format!("version {version}"),
        Some(version) => format!("the version `{version}`, which does not start with a number"),
        None => "no version".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::Target;

    /// Files by path; a path ending in `/` is a directory without files.
    #[derive(Default)]
    struct Files(BTreeMap<PathBuf, String>);

    impl Files {
        fn with(mut self, path: &str, text: &str) -> Self {
            self.0.insert(PathBuf::from(path), text.to_owned());
            self
        }
    }

    impl Machine for Files {
        fn read(&mut self, path: &Path) -> Result<Option<String>, String> {
            if path.starts_with("/denied") {
                return Err("permission denied".to_owned());
            }
            Ok(self.0.get(path).cloned())
        }

        fn is_file(&mut self, path: &Path) -> bool {
            self.0.contains_key(path)
        }
    }

    fn all_args(flags: &SystemFlags) -> Vec<String> {
        let mut args = flags.link_args();
        args.extend(flags.run_path_args());
        args
    }

    fn linux() -> Defaults {
        Defaults::for_host(&Target::from_triple("x86_64-linux-gnu"))
    }

    fn finder(files: Files, search: &[&str]) -> Finder<Files> {
        Finder::new(files, search.iter().map(PathBuf::from).collect(), linux())
    }

    fn wanted(entries: &[(&str, &str, &[&str])]) -> BTreeMap<ModuleName, SystemDependency> {
        entries
            .iter()
            .map(|(key, req, alternatives)| {
                let dependency = SystemDependency {
                    version: req.parse().unwrap(),
                    pkg_config: alternatives.iter().map(|name| name.parse().unwrap()).collect(),
                };
                (key.parse().unwrap(), dependency)
            })
            .collect()
    }

    fn package() -> PackageName {
        "app".parse().unwrap()
    }

    fn conan(dir: &str, names: &[&str]) -> Files {
        let mut files = Files::default();
        for name in names {
            let text = super::super::fixture(&format!("{dir}/{name}.pc"));
            assert!(!text.is_empty(), "{dir}/{name}.pc");
            files = files.with(&format!("/gen/{name}.pc"), text);
        }
        files
    }

    #[test]
    fn the_file_of_the_module_found_gives_its_variables() {
        let qt = "prefix=/opt/qt\nlibexecdir=${prefix}/libexec\nName: Qt6Core\nVersion: 6.12.1\n";
        let mut finder = finder(Files::default().with("/gen/Qt6Core.pc", qt), &["/gen"]);
        let wanted = wanted(&[("Qt6", "6", &["Qt6Core"])]);
        let (key, dependency) = wanted.iter().next().unwrap();
        let file = finder.file(&package(), key, dependency).unwrap();
        assert_eq!(file.path, Path::new("/gen/Qt6Core.pc"));
        assert_eq!(file.variables["libexecdir"], "/opt/qt/libexec");
        let old = wanted_one("Qt6Core", ">=7");
        let error = finder.file(&package(), &old.0, &old.1).unwrap_err().to_string();
        assert!(error.contains("needs version >=7, but /gen/Qt6Core.pc"), "{error}");
    }

    fn wanted_one(key: &str, req: &str) -> (ModuleName, SystemDependency) {
        (
            key.parse().unwrap(),
            SystemDependency { version: req.parse().unwrap(), pkg_config: Vec::new() },
        )
    }

    #[test]
    fn conan_1_chains_are_followed_and_their_run_paths_replaced() {
        let files = conan("conan1", &["zlib", "fmt", "_fmt", "boost_filesystem", "boost_atomic", "boost_system", "_libboost"])
            .with("/gen/boost.pc", "Name: boost\nVersion: 1.86.0\nCflags: -DBOOST_ALL_NO_LIB\n")
            .with("/root/.conan/data/fmt/11.0.2/_/_/package/31371ab1d1ec23ab0ade84ed586e4de38d958063/lib/libfmt.so", "");
        let mut finder = finder(files, &["/gen"]);
        let resolved = finder
            .resolve(&package(), &wanted(&[("fmt", ">=11", &[]), ("zlib", "^1.2", &[])]), false)
            .unwrap();
        let fmt_lib =
            "/root/.conan/data/fmt/11.0.2/_/_/package/31371ab1d1ec23ab0ade84ed586e4de38d958063/lib";
        let zlib_lib =
            "/root/.conan/data/zlib/1.3.1/_/_/package/1748639999ed79b998e4fe4a6d292ed8e874736a/lib";
        assert_eq!(
            all_args(&resolved.flags),
            [
                format!("-L{fmt_lib}"),
                format!("-L{zlib_lib}"),
                "-lfmt".to_owned(),
                "-lm".to_owned(),
                "-lz".to_owned(),
                format!("-Wl,-rpath,{fmt_lib}"),
            ],
            "the run paths of the files are gone; fracht's own is there for the shared library it found"
        );
        assert_eq!(resolved.flags.libraries, [PathBuf::from(format!("{fmt_lib}/libfmt.so"))]);
        assert!(resolved.flags.compile.contains(&"-DFMT_SHARED".to_owned()));
        let found: Vec<(&str, &str)> =
            resolved.found.iter().map(|f| (f.key.as_str(), f.module.as_str())).collect();
        assert_eq!(found, [("fmt", "fmt"), ("zlib", "zlib")]);
        assert_eq!(resolved.flags.pc_dirs, [PathBuf::from("/gen")]);
        assert!(
            resolved.flags.prefixes.contains(&PathBuf::from(zlib_lib).parent().unwrap().to_owned())
        );

        let boost = finder
            .resolve(
                &package(),
                &wanted(&[(
                    "boost-filesystem",
                    ">=1.80",
                    &["boost-filesystem", "boost_filesystem"],
                )]),
                false,
            )
            .unwrap();
        assert_eq!(boost.found[0].module, "boost_filesystem", "the second name was found");
        let libs: Vec<&str> = boost.flags.link.iter().map(|item| item.0[0].as_str()).collect();
        assert_eq!(
            libs,
            ["-lboost_filesystem", "-lboost_atomic", "-lrt", "-lpthread"],
            "boost_system has headers only"
        );
        assert!(boost.flags.compile.contains(&"-DBOOST_ALL_NO_LIB".to_owned()));
    }

    #[test]
    fn libraries_come_before_what_they_require_and_once() {
        let files = Files::default()
            .with("/pc/a.pc", "Version: 1\nLibs: -la\nRequires: c, b\n")
            .with("/pc/b.pc", "Version: 1\nLibs: -lb -lshared\nRequires: c\n")
            .with(
                "/pc/c.pc",
                "Version: 1\nLibs: -lc -lshared\nCflags: -I/usr/include -I/c/include\n",
            )
            .with(
                "/pc/d.pc",
                "Version: 1\nLibs: -L/usr/lib64 -L/d/lib -ld /d/lib/obj.o /d/lib/obj.o\n",
            );
        let resolved = finder(files, &["/pc"])
            .resolve(&package(), &wanted(&[("a", "*", &[]), ("d", "*", &[])]), false)
            .unwrap();
        assert_eq!(
            all_args(&resolved.flags),
            ["-L/d/lib", "-la", "-lb", "-lc", "-lshared", "-ld", "/d/lib/obj.o"]
        );
        assert_eq!(resolved.flags.include_dirs, [PathBuf::from("/c/include")]);
    }

    #[test]
    fn a_framework_directory_gets_a_run_path_once_unless_it_is_the_systems() {
        let files = Files::default()
            .with(
                "/pc/qt.pc",
                "Version: 6\nLibs: -F/qt/lib -framework QtCore -framework QtGui -F /other \
                 -framework Other -framework QtCore -framework Cocoa -lm\n",
            )
            .with(
                "/pc/sys.pc",
                "Version: 1\nLibs: -F/System/Library/Frameworks -F/qt/lib \
                 -framework CoreFoundation -framework Gone\n",
            )
            .with("/qt/lib/QtCore.framework/QtCore", "")
            .with("/qt/lib/QtGui.framework/QtGui", "")
            .with("/other/Other.framework/Other", "")
            .with("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation", "");
        let resolved = finder(files, &["/pc"])
            .resolve(&package(), &wanted(&[("qt", "*", &[]), ("sys", "*", &[])]), false)
            .unwrap();
        assert_eq!(
            all_args(&resolved.flags),
            [
                "-framework",
                "QtGui",
                "-F/other",
                "-framework",
                "Other",
                "-framework",
                "QtCore",
                "-framework",
                "Cocoa",
                "-lm",
                "-F/System/Library/Frameworks",
                "-F/qt/lib",
                "-framework",
                "CoreFoundation",
                "-framework",
                "Gone",
                "-Wl,-rpath,/qt/lib",
                "-Wl,-rpath,/other",
            ],
            "each item once at its last place, one run path for a directory"
        );
        let linked = finder(
            Files::default()
                .with("/pc/qt.pc", "Version: 6\nLibs: -F/qt/lib -framework QtCore\n")
                .with("/qt/lib/QtCore.framework/QtCore", ""),
            &["/pc"],
        )
        .resolve(&package(), &wanted(&[("qt", "*", &[])]), true)
        .unwrap();
        assert!(linked.flags.run_paths.is_empty(), "a static link has none");
    }

    #[test]
    fn private_parts_count_for_a_static_link_or_where_only_an_archive_is_there() {
        let files = || {
            Files::default()
                .with("/pc/png.pc", "Version: 1.6\nLibs: -L/png/lib -lpng\nLibs.private: -lm\nRequires.private: zlib\n")
                .with("/pc/zlib.pc", "Version: 1.3\nLibs: -L/z/lib -lz\nCflags: -I/z/include\n")
                .with("/z/lib/libz.so", "")
                .with("/z/lib/libz.a", "")
        };
        let png = wanted(&[("png", ">=1.6", &[])]);
        let shared = files().with("/png/lib/libpng.so", "").with("/png/lib/libpng.a", "");
        let resolved = finder(shared, &["/pc"]).resolve(&package(), &png, false).unwrap();
        assert_eq!(all_args(&resolved.flags), ["-L/png/lib", "-lpng", "-Wl,-rpath,/png/lib"]);
        assert_eq!(
            resolved.flags.include_dirs,
            [PathBuf::from("/z/include")],
            "private modules still compile"
        );

        let archive = files().with("/png/lib/libpng.a", "");
        let resolved = finder(archive, &["/pc"]).resolve(&package(), &png, false).unwrap();
        assert_eq!(
            all_args(&resolved.flags),
            ["-L/png/lib", "-L/z/lib", "-lpng", "-lm", "-lz", "-Wl,-rpath,/z/lib"]
        );
        assert_eq!(
            resolved.flags.libraries,
            [PathBuf::from("/png/lib/libpng.a"), PathBuf::from("/z/lib/libz.so")]
        );

        let shared = files().with("/png/lib/libpng.so", "").with("/png/lib/libpng.a", "");
        let resolved = finder(shared, &["/pc"]).resolve(&package(), &png, true).unwrap();
        assert_eq!(all_args(&resolved.flags), ["-L/png/lib", "-L/z/lib", "-lpng", "-lm", "-lz"]);
        assert_eq!(
            resolved.flags.libraries,
            [PathBuf::from("/png/lib/libpng.a"), PathBuf::from("/z/lib/libz.a")]
        );
    }

    #[test]
    fn missing_modules_and_versions_name_the_package_the_chain_and_the_directories() {
        let files = Files::default()
            .with("/pc/widgets.pc", "Version: 6.5\nRequires: gui\n")
            .with("/pc/gui.pc", "Version: 6.5\nRequires: core >= 6.6, missing\n")
            .with("/pc/core.pc", "Version: 6.5.1\n")
            .with("/pc/odd.pc", "Version: cci.20210118\n")
            .with("/pc/loop-a.pc", "Version: 1\nRequires: loop-b\n")
            .with("/pc/loop-b.pc", "Requires: loop-a\n")
            .with("/pc/broken.pc", "Name: x\nnonsense\n")
            .with("/pc/uses-broken.pc", "Requires: broken\n");
        let mut finder = finder(files, &["/pc", "/more"]);
        let mut message = |entries: &[(&str, &str, &[&str])]| match finder.resolve(
            &package(),
            &wanted(entries),
            false,
        ) {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.to_string(),
        };
        assert_eq!(
            message(&[("zlib", "*", &[])]),
            "system dependency `zlib` of package `app` was not found\n  \
             looked for zlib.pc in:\n    /pc\n    /more\n  \
             install the development package of the library, which has zlib.pc, \
             or add the directory of zlib.pc to PKG_CONFIG_PATH"
        );
        assert!(message(&[("b", "*", &["b-x", "b_x"])]).contains("looked for b-x.pc or b_x.pc in"));
        assert_eq!(
            message(&[("core", ">=7", &[])]),
            "system dependency `core` of package `app` needs version >=7, but /pc/core.pc has version 6.5.1\n  \
             install a version that fits and add the directory of its .pc file to PKG_CONFIG_PATH, \
             or change the requirement under [system-dependencies]"
        );
        assert!(
            message(&[("odd", "^1", &[])])
                .contains("has the version `cci.20210118`, which does not start with a number")
        );
        assert_eq!(message(&[("odd", "*", &[])]), "ok");
        assert_eq!(
            message(&[("widgets", "6", &[])]),
            "system dependency `widgets` of package `app` requires `core >= 6.6`: \
             widgets -> gui -> core (named in /pc/gui.pc)\n  \
             but /pc/core.pc has version 6.5.1; install a version of core that fits, \
             or add the directory of its .pc file to PKG_CONFIG_PATH"
        );
        let files = Files::default()
            .with("/pc/gui.pc", "Requires: missing\n")
            .with("/pc/w.pc", "Requires: gui\n");
        let error = super::Finder::new(files, vec!["/pc".into()], linux())
            .resolve(&package(), &wanted(&[("w", "*", &[])]), false)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(
                "`missing` was not found, which system dependency `w` of package `app` requires: \
                 w -> gui -> missing (named in /pc/gui.pc)\n  looked for missing.pc in:\n    /pc\n"
            ),
            "{error}"
        );
        assert!(
            message(&[("loop-a", "*", &[])])
                .contains("require each other in a circle: loop-a -> loop-b -> loop-a")
        );
        let broken = message(&[("uses-broken", "*", &[])]);
        assert!(broken.starts_with("/pc/broken.pc, line 2: `nonsense` is neither"), "{broken}");
        assert!(
            broken.contains("read for system dependency `uses-broken` of package `app`"),
            "{broken}"
        );

        let mut denied = super::Finder::new(Files::default(), vec!["/denied".into()], linux());
        let error = denied.resolve(&package(), &wanted(&[("z", "*", &[])]), false).unwrap_err();
        assert!(
            error.to_string().starts_with("cannot read /denied/z.pc: permission denied"),
            "{error}"
        );
    }

    #[test]
    fn check_finds_one_dependency() {
        let files = Files::default().with("/pc/z.pc", "Version: 1.3.1\n");
        let mut finder = finder(files, &["/pc"]);
        let found = finder
            .check(&package(), &"z".parse().unwrap(), &wanted(&[("z", "*", &[])])["z"])
            .unwrap();
        assert_eq!(
            (found.version.as_deref(), found.path),
            (Some("1.3.1"), PathBuf::from("/pc/z.pc"))
        );
    }
}
