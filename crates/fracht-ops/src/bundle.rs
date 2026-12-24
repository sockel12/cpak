//! Reads what programs load and writes the bundle: `bin/`, `lib/`, what
//! `Frameworks/`, what `[[bundle.copy]]` names and the start scripts.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fracht_core::bundle::{self, BundlePath, CopySource, Files, FoundFramework};
use fracht_core::elf::{self, Dynamic, ElfError};
use fracht_core::macho::{self, Change, Cpu, Edit, MachO, MachOError, Placed, WalkError};
use fracht_core::pkg_config::Defaults;
use fracht_core::plan::{CommandSpec, Executable};
use fracht_core::target::{Os, Target};

use crate::fsx::{self, IoError, error};
use crate::tools;

/// Symbolic links followed one after another before fracht gives up, as the
/// system does.
const MAX_LINKS: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("cannot bundle {}: {source}", path.display())]
    Unreadable { path: PathBuf, source: ElfError },
    #[error("cannot bundle {}: {source}", path.display())]
    UnreadableMachO { path: PathBuf, source: MachOError },
    #[error(
        "cannot bundle {}: it is no ELF file, and fracht bundles shared libraries of ELF files, \
         for Linux, and of Mach-O files, for macOS, only\n  \
         it is linked with shared libraries from {dirs}; for this target a bundle can hold only \
         programs that load no shared library but the system's",
        program.display()
    )]
    UnknownFormat { program: PathBuf, dirs: String },
    #[error(
        "cannot bundle {}: it is no Mach-O file with code for {arch}, the processor the compiler \
         builds for\n  fracht bundles programs for macOS as Mach-O files; check that the compiler \
         builds for macOS on this processor",
        program.display()
    )]
    NoCode { program: PathBuf, arch: String },
    #[error("cannot bundle: {0}")]
    Walk(#[from] WalkError),
    #[error(
        "cannot bundle for macOS: {tool} is neither next to the compiler {} nor in PATH\n  \
         fracht changes the libraries in the bundle with install_name_tool and signs them with \
         codesign; both come with the Xcode command line tools: xcode-select --install",
        compiler.display()
    )]
    ToolMissing { tool: &'static str, compiler: PathBuf },
    #[error(
        "cannot change {} in the bundle: {} failed ({status})\n  {}{advice}",
        file.display(),
        program.display(),
        stderr.trim().replace('\n', "\n  ")
    )]
    ChangeFailed { file: PathBuf, program: PathBuf, status: String, stderr: String, advice: String },
    #[error(transparent)]
    Tool(#[from] tools::ToolError),
    #[error(
        "[[bundle.copy]] of package `{package}` copies from `{from}`, but no program that fracht \
         starts gets `{name}`\n  \
         name a variable of [run.env] or of the run environment that `fracht metadata` lists \
         under `run-environment`, or copy from a path inside the package"
    )]
    UnknownVariable { package: String, from: CopySource, name: String },
    #[error(
        "[[bundle.copy]] of package `{package}` copies from `{from}`, which does not exist\n  \
         looked for {}",
        path.display()
    )]
    Missing { package: String, from: CopySource, path: PathBuf },
    #[error(
        "[[bundle.copy]] of package `{package}` copies {}, a symbolic link to {}, which leads out of `{from}`\n  \
         fracht copies a link only as what it points to inside what is copied; \
         copy that with an entry of its own",
        link.display(),
        target.display()
    )]
    LinkOutside { package: String, from: CopySource, link: PathBuf, target: PathBuf },
    #[error(
        "[[bundle.copy]] of package `{package}` copies from `{from}`, which is {}, outside the \
         package's directory {}\n  \
         a dependency's entries may copy only what lies inside its own directory; \
         if the bundle needs it, copy it with an entry of your own package",
        path.display(),
        root.display()
    )]
    CopiesOutside { package: String, from: CopySource, path: PathBuf, root: PathBuf },
    #[error(
        "two different files would be `{path}` in the bundle: {first} and {second}\n  \
         give one of them another `to` under [[bundle.copy]]"
    )]
    Conflict { path: String, first: Owner, second: Owner },
    #[error(
        "`{path}` in the bundle would be a file, {file}, and a directory for {inside}\n  \
         give one of them another `to` under [[bundle.copy]]"
    )]
    FileAndDir { path: String, file: Owner, inside: Owner },
    #[error(
        "{owner} would be `{place}` in the bundle, which is not a path inside it\n  \
         a path in the bundle is relative and has no empty part, `.` or `..`; \
         rename what gives it that name"
    )]
    Outside { place: String, owner: Owner },
    #[error(
        "{} is not a directory, but fracht writes the bundle into a directory of that name\n  \
         move or rename it",
        path.display()
    )]
    NotADir { path: PathBuf },
}

/// Who puts a file into the bundle, as messages name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    Program(String),
    Library(PathBuf),
    Framework(PathBuf),
    Copy { package: String, from: CopySource, path: PathBuf },
    Script(String),
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Program(name) => write!(f, "the program `{name}`"),
            Self::Library(path) => write!(f, "the library {}", path.display()),
            Self::Framework(path) => write!(f, "the framework {}", path.display()),
            Self::Copy { package, from, path } => {
                write!(f, "{} from `{from}` of package `{package}`", path.display())
            }
            Self::Script(name) => write!(f, "the start script of `{name}`"),
        }
    }
}

/// The dynamic section of the file at `path`, or `None` if it is no ELF file.
pub fn dynamic(path: &Path) -> Result<Option<Dynamic>, BundleError> {
    let bytes = fsx::read(path)?;
    match elf::read(&bytes) {
        Ok(dynamic) => Ok(Some(dynamic)),
        Err(ElfError::NotElf) => Ok(None),
        Err(source) => Err(BundleError::Unreadable { path: path.to_owned(), source }),
    }
}

/// The Mach-O file at `path`, or `None` if it is none.
pub fn mach_o(path: &Path) -> Result<Option<MachO>, BundleError> {
    let bytes = fsx::read(path)?;
    match macho::read(&bytes) {
        Ok(file) => Ok(Some(file)),
        Err(MachOError::NotMachO) => Ok(None),
        Err(source) => Err(BundleError::UnreadableMachO { path: path.to_owned(), source }),
    }
}

/// The tools that change the copies in a bundle for macOS.
#[derive(Clone, Debug)]
pub struct MacTools {
    install_name_tool: PathBuf,
    codesign: PathBuf,
}

impl MacTools {
    /// From what [`crate::detect::bundle_tools`] found next to `compiler`.
    pub fn new(
        found: &[(&'static str, Option<PathBuf>)],
        compiler: &Path,
    ) -> Result<Self, BundleError> {
        let tool = |name: &'static str| {
            let path =
                found.iter().find(|(tool, _)| *tool == name).and_then(|(_, path)| path.clone());
            path.ok_or_else(|| BundleError::ToolMissing {
                tool: name,
                compiler: compiler.to_owned(),
            })
        };
        Ok(Self {
            install_name_tool: tool(macho::INSTALL_NAME_TOOL)?,
            codesign: tool(macho::CODESIGN)?,
        })
    }

    /// Changes `file` as `edits` say and signs it anew, showing each command to `show` first.
    pub fn change(
        &self,
        file: &Path,
        edits: &[Edit],
        show: &dyn Fn(&CommandSpec),
    ) -> Result<(), BundleError> {
        self.edit(file, edits, show)?;
        self.sign(file, show)
    }

    /// Changes `file` as `edits` say.
    pub fn edit(
        &self,
        file: &Path,
        edits: &[Edit],
        show: &dyn Fn(&CommandSpec),
    ) -> Result<(), BundleError> {
        let invocation = macho::install_name_tool(&self.install_name_tool, file, edits);
        self.run(file, invocation, show)
    }

    /// Signs `path` anew: a file, or a framework directory with what it seals.
    pub fn sign(&self, path: &Path, show: &dyn Fn(&CommandSpec)) -> Result<(), BundleError> {
        self.run(path, macho::codesign(&self.codesign, path), show)
    }

    fn run(
        &self,
        file: &Path,
        invocation: fracht_core::compiler::Invocation,
        show: &dyn Fn(&CommandSpec),
    ) -> Result<(), BundleError> {
        let cwd = file.parent().map(Path::to_owned).unwrap_or_default();
        let command =
            CommandSpec { program: invocation.program, args: invocation.args, cwd: cwd.clone() };
        show(&command);
        let outcome = tools::run(&command)?;
        if !outcome.success {
            let advice = if outcome.stderr.contains("do not fit") {
                "\n  the file has no room for the names that load its libraries from the \
                 bundle; link it with -Wl,-headerpad_max_install_names"
            } else if outcome.stderr.contains("bundle format") {
                "\n  a framework needs `Resources/Info.plist` of the version that is loaded, \
                 with the key CFBundleExecutable"
            } else {
                ""
            };
            return Err(BundleError::ChangeFailed {
                file: file.to_owned(),
                program: command.program,
                status: outcome.status,
                stderr: outcome.stderr,
                advice: advice.to_owned(),
            });
        }
        Ok(())
    }
}

/// The machine's files, as the walk reads them.
pub struct MachineFiles;

impl Files for MachineFiles {
    fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
        fs::read(path).ok()
    }

    fn canonical(&mut self, path: &Path) -> Option<PathBuf> {
        fs::canonicalize(path).ok()
    }
}

/// A `[[bundle.copy]]` entry of a package, with where it copies from.
#[derive(Clone, Debug)]
pub struct CopyRequest {
    pub package: String,
    pub from: CopySource,
    pub to: BundlePath,
    pub source: PathBuf,
}

/// Where `from` of `package` copies from: below `package_dir`, or below
/// the first directory of what `variables` holds for the variable it
/// names. The second value says the variable named several directories.
pub fn source_of(
    package: &str,
    package_dir: &Path,
    from: &CopySource,
    variables: &BTreeMap<String, String>,
) -> Result<(PathBuf, bool), BundleError> {
    match from {
        CopySource::Package(path) => Ok((package_dir.join(path.as_str()), false)),
        CopySource::Variable { name, below } => {
            let value = variables.get(name.as_str());
            let mut dirs = value.into_iter().flat_map(|value| value.split(':'));
            let Some(first) = dirs.find(|dir| !dir.is_empty()) else {
                return Err(BundleError::UnknownVariable {
                    package: package.to_owned(),
                    from: from.clone(),
                    name: name.to_string(),
                });
            };
            let several = dirs.any(|dir| !dir.is_empty());
            let base = PathBuf::from(first);
            Ok((below.as_ref().map_or(base.clone(), |below| base.join(below.as_str())), several))
        }
    }
}

/// `source`, where `from` of a dependency copies from, if it lies inside
/// `package_dir`, the dependency's own directory, once symbolic links are
/// resolved: a dependency may not put the user's other files into the bundle.
pub fn inside_package(
    package: &str,
    package_dir: &Path,
    from: &CopySource,
    source: &Path,
) -> Result<PathBuf, BundleError> {
    let resolved = fs::canonicalize(source).map_err(|_| BundleError::Missing {
        package: package.to_owned(),
        from: from.clone(),
        path: source.to_owned(),
    })?;
    let root = fs::canonicalize(package_dir).map_err(error("inspect", package_dir))?;
    if !resolved.starts_with(&root) {
        return Err(BundleError::CopiesOutside {
            package: package.to_owned(),
            from: from.clone(),
            path: resolved,
            root,
        });
    }
    Ok(source.to_owned())
}

/// What goes into the bundle, by path inside it.
#[derive(Debug, Default)]
pub struct Contents {
    files: BTreeMap<String, (Content, Owner)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Content {
    File {
        path: PathBuf,
        executable: bool,
    },
    Text {
        text: String,
        executable: bool,
    },
    /// A symbolic link, with the target as it is written.
    Link {
        target: String,
    },
}

impl Contents {
    pub fn program(&mut self, name: &str, path: &Path) -> Result<(), BundleError> {
        let place = format!("{}/{name}", bundle::BIN_DIR);
        let content = Content::File { path: path.to_owned(), executable: true };
        self.add(place, content, Owner::Program(name.to_owned()))
    }

    pub fn library(&mut self, file_name: &str, path: &Path) -> Result<(), BundleError> {
        let place = format!("{}/{file_name}", bundle::LIB_DIR);
        let content = Content::File { path: path.to_owned(), executable: false };
        self.add(place, content, Owner::Library(path.to_owned()))
    }

    /// Adds what makes the directory of `framework` a framework: its
    /// binary, `Resources` of the version that is loaded and the links
    /// `Versions/Current`, `<Name>` and `Resources`, as links inside the
    /// bundle. `Headers`, debug variants and anything else stay behind.
    /// Returns the notes on links that are not copied.
    pub fn framework(&mut self, framework: &FoundFramework) -> Result<Vec<String>, BundleError> {
        let owner = || Owner::Framework(framework.dir.clone());
        let place_dir = framework.place_dir();
        let shown = format!("{}.framework", framework.name);
        let mut notes = Vec::new();
        let binary = Content::File { path: framework.path.clone(), executable: true };
        self.add(framework.place(), binary, owner())?;

        let (resources, resources_place) = match &framework.version {
            Some(version) => (
                framework.dir.join("Versions").join(version).join("Resources"),
                format!("{place_dir}/Versions/{version}/Resources"),
            ),
            None => (framework.dir.join("Resources"), format!("{place_dir}/Resources")),
        };
        let has_resources = fs::metadata(&resources).is_ok_and(|metadata| metadata.is_dir());
        if has_resources {
            let mut list = FrameworkList { framework, shown: &shown, notes: &mut notes };
            let found = list.below(&resources, &resources, &resources_place)?;
            for (place, content) in found {
                self.add(place, content, owner())?;
            }
        }
        let Some(version) = &framework.version else {
            let plist = framework.dir.join("Info.plist");
            if plist.is_file() {
                let content = Content::File { path: plist, executable: false };
                self.add(format!("{place_dir}/Info.plist"), content, owner())?;
            }
            return Ok(notes);
        };
        let name = &framework.name;
        let mut links = vec![
            ("Versions/Current".to_owned(), version.clone()),
            (name.clone(), format!("Versions/Current/{name}")),
        ];
        if has_resources {
            links.push(("Resources".to_owned(), "Versions/Current/Resources".to_owned()));
        }
        for (link, target) in links {
            let at = framework.dir.join(&link);
            let leads_out = fs::symlink_metadata(&at).is_ok_and(|metadata| metadata.is_symlink())
                && fs::read_link(&at)
                    .is_ok_and(|to| bundle::link_inside(&framework.dir, &at, &to).is_none());
            if leads_out {
                let to = fs::read_link(&at).unwrap_or_default();
                notes.push(bundle::framework_link_left_out(&shown, &link, &to.to_string_lossy()));
                continue;
            }
            self.add(format!("{place_dir}/{link}"), Content::Link { target }, owner())?;
        }
        Ok(notes)
    }

    pub fn script(&mut self, program: &str, text: String) -> Result<(), BundleError> {
        let content = Content::Text { text, executable: true };
        self.add(program.to_owned(), content, Owner::Script(program.to_owned()))
    }

    /// Adds the file or directory of `request`, a directory with
    /// everything below it in sorted order. Returns the files it added,
    /// each with its place in the bundle.
    pub fn copy(&mut self, request: &CopyRequest) -> Result<Vec<(String, PathBuf)>, BundleError> {
        let mut found = Vec::new();
        let missing = || BundleError::Missing {
            package: request.package.clone(),
            from: request.from.clone(),
            path: request.source.clone(),
        };
        let metadata = fs::metadata(&request.source).map_err(|_| missing())?;
        if metadata.is_dir() {
            list(request, &request.source, String::new(), &mut found)?;
        } else {
            found.push((String::new(), request.source.clone()));
        }
        let mut added = Vec::new();
        for (relative, path) in found {
            let place = match relative.as_str() {
                "" => request.to.as_str().to_owned(),
                relative => format!("{}/{relative}", request.to.as_str()),
            };
            let executable = is_executable(&path);
            let owner = Owner::Copy {
                package: request.package.clone(),
                from: request.from.clone(),
                path: path.clone(),
            };
            self.add(place.clone(), Content::File { path: path.clone(), executable }, owner)?;
            added.push((place, path));
        }
        Ok(added)
    }

    fn add(&mut self, place: String, content: Content, owner: Owner) -> Result<(), BundleError> {
        if !bundle::is_place(&place) {
            return Err(BundleError::Outside { place, owner });
        }
        if let Some((existing, first)) = self.files.get(&place) {
            if !same(existing, &content)? {
                let first = first.clone();
                return Err(BundleError::Conflict { path: place, first, second: owner });
            }
            return Ok(());
        }
        let mut parent = Path::new(&place).parent();
        while let Some(dir) = parent.filter(|dir| !dir.as_os_str().is_empty()) {
            let dir_text = dir.to_string_lossy().into_owned();
            if let Some((_, file)) = self.files.get(&dir_text) {
                let file = file.clone();
                return Err(BundleError::FileAndDir { path: dir_text, file, inside: owner });
            }
            parent = dir.parent();
        }
        let inside = format!("{place}/");
        let below = self.files.range(inside.clone()..).next();
        if let Some((_, (_, other))) = below.filter(|(path, _)| path.starts_with(&inside)) {
            let inside = other.clone();
            return Err(BundleError::FileAndDir { path: place, file: owner, inside });
        }
        self.files.insert(place, (content, owner));
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Writes everything into `dir`, which is emptied first.
    pub fn write(&self, dir: &Path) -> Result<(), BundleError> {
        match fs::symlink_metadata(dir) {
            Ok(metadata) if metadata.is_file() => {
                return Err(BundleError::NotADir { path: dir.to_owned() });
            }
            Ok(metadata) if metadata.is_symlink() => fsx::remove_file(dir)?,
            _ => fsx::remove_dir_all(dir)?,
        }
        fsx::create_dir_all(dir)?;
        for (place, (content, _)) in &self.files {
            let target = dir.join(place);
            if let Some(parent) = target.parent() {
                fsx::create_dir_all(parent)?;
            }
            let executable = match content {
                Content::File { path, executable } => {
                    fs::copy(path, &target).map_err(error("copy", path))?;
                    *executable
                }
                Content::Text { text, executable } => {
                    fsx::write(&target, text)?;
                    *executable
                }
                Content::Link { target: to } => {
                    link(to, &target)?;
                    continue;
                }
            };
            set_mode(&target, executable)?;
        }
        Ok(())
    }
}

fn same(a: &Content, b: &Content) -> Result<bool, BundleError> {
    if a == b {
        return Ok(true);
    }
    let bytes = |content: &Content| -> Result<Vec<u8>, BundleError> {
        Ok(match content {
            Content::File { path, .. } => fsx::read(path)?,
            Content::Text { text, .. } => text.clone().into_bytes(),
            Content::Link { target } => target.clone().into_bytes(),
        })
    };
    Ok(bytes(a)? == bytes(b)?)
}

/// The files and links of the `Resources` of a framework, with what a
/// framework does not carry left out.
struct FrameworkList<'a> {
    framework: &'a FoundFramework,
    shown: &'a str,
    notes: &'a mut Vec<String>,
}

impl FrameworkList<'_> {
    /// What is below `dir`, in `place`, in sorted order. A link stays a
    /// link if it points, relative to itself, to something below `root`.
    fn below(
        &mut self,
        root: &Path,
        dir: &Path,
        place: &str,
    ) -> Result<Vec<(String, Content)>, BundleError> {
        let entries = fs::read_dir(dir).map_err(error("read", dir))?;
        let mut names: Vec<_> = entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<Result<_, io::Error>>()
            .map_err(error("read", dir))?;
        names.sort();
        let mut found = Vec::new();
        for name in names {
            let path = dir.join(&name);
            let name = name.to_string_lossy();
            if name.ends_with(".dSYM") || name.ends_with(".prl") {
                continue;
            }
            let place = format!("{place}/{name}");
            let metadata = fs::symlink_metadata(&path).map_err(error("inspect", &path))?;
            if metadata.is_symlink() {
                let target = fs::read_link(&path).map_err(error("read", &path))?;
                let inside =
                    !target.is_absolute() && bundle::link_inside(root, &path, &target).is_some();
                if inside {
                    let target = target.to_string_lossy().into_owned();
                    found.push((place, Content::Link { target }));
                } else {
                    let at = path.strip_prefix(&self.framework.dir).unwrap_or(&path);
                    let note = bundle::framework_link_left_out(
                        self.shown,
                        &at.to_string_lossy(),
                        &target.to_string_lossy(),
                    );
                    self.notes.push(note);
                }
            } else if metadata.is_dir() {
                found.extend(self.below(root, &path, &place)?);
            } else {
                let executable = is_executable(&path);
                found.push((place, Content::File { path, executable }));
            }
        }
        Ok(found)
    }
}

/// The files below `dir`, which is `relative` below the copied tree, in
/// sorted order. A symbolic link is listed as what it leads to, which must
/// be inside the tree.
fn list(
    request: &CopyRequest,
    dir: &Path,
    relative: String,
    found: &mut Vec<(String, PathBuf)>,
) -> Result<(), BundleError> {
    let entries = fs::read_dir(dir).map_err(error("read", dir))?;
    let mut names: Vec<_> = entries
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<_, io::Error>>()
        .map_err(error("read", dir))?;
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let name = name.to_string_lossy();
        let relative =
            if relative.is_empty() { name.into_owned() } else { format!("{relative}/{name}") };
        let resolved = resolve(request, &path)?;
        if resolved.is_dir() {
            list(request, &resolved, relative, found)?;
        } else {
            found.push((relative, resolved));
        }
    }
    Ok(())
}

/// `path` with its symbolic links followed, each of which must lead to a
/// place inside the copied tree.
fn resolve(request: &CopyRequest, path: &Path) -> Result<PathBuf, BundleError> {
    let mut current = path.to_owned();
    for _ in 0..MAX_LINKS {
        let metadata = fs::symlink_metadata(&current).map_err(error("inspect", &current))?;
        if !metadata.is_symlink() {
            return Ok(current);
        }
        let target = fs::read_link(&current).map_err(error("read", &current))?;
        let Some(inside) = bundle::link_inside(&request.source, &current, &target) else {
            return Err(BundleError::LinkOutside {
                package: request.package.clone(),
                from: request.from.clone(),
                link: path.to_owned(),
                target,
            });
        };
        current = inside;
    }
    Err(error("follow", path)(io::Error::other("too many levels of symbolic links")).into())
}

#[cfg(unix)]
fn link(target: &str, at: &Path) -> Result<(), BundleError> {
    std::os::unix::fs::symlink(target, at).map_err(error("link", at))?;
    Ok(())
}

#[cfg(not(unix))]
fn link(_: &str, _: &Path) -> Result<(), BundleError> {
    Ok(())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_: &Path) -> bool {
    false
}

#[cfg(unix)]
fn set_mode(path: &Path, executable: bool) -> Result<(), BundleError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(error("change", path))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: bool) -> Result<(), BundleError> {
    Ok(())
}

/// The shared libraries of a bundle, found in ELF files for Linux and the
/// others, or in Mach-O files for macOS, from the programs and then from
/// the copied files that load libraries.
pub enum Libraries {
    Elf {
        starts: Vec<elf::Start>,
        walk: elf::Walk,
        defaults: Defaults,
        dirs: Vec<PathBuf>,
        copied: Vec<elf::Start>,
    },
    MachO {
        cpu: Cpu,
        starts: Vec<macho::Start>,
        walk: macho::Walk,
        executable_dir: PathBuf,
        dirs: Vec<PathBuf>,
        /// Each with its place in the bundle.
        copied: Vec<(String, macho::Start)>,
    },
}

impl Libraries {
    /// Reads `programs`, built for `target` and linked with `run_paths`.
    pub fn of(
        target: &Target,
        programs: &[Executable],
        run_paths: &[PathBuf],
    ) -> Result<Self, BundleError> {
        if target.os != Some(Os::Macos) {
            let mut starts = Vec::new();
            for program in programs {
                match dynamic(&program.path)? {
                    Some(dynamic) => {
                        starts.push(elf::Start { path: program.path.clone(), dynamic });
                    }
                    None if !run_paths.is_empty() => {
                        let dirs: Vec<String> =
                            run_paths.iter().map(|dir| dir.display().to_string()).collect();
                        let program = program.path.clone();
                        return Err(BundleError::UnknownFormat { program, dirs: dirs.join(", ") });
                    }
                    None => {}
                }
            }
            let defaults = Defaults::for_host(target);
            let (walk, dirs, copied) = (elf::Walk::default(), Vec::new(), Vec::new());
            return Ok(Self::Elf { starts, walk, defaults, dirs, copied });
        }
        let cpu = target.arch.and_then(Cpu::of);
        let mut starts = Vec::new();
        for program in programs {
            match (cpu, mach_o(&program.path)?) {
                (Some(cpu), Some(file)) if file.image(cpu).is_some() => {
                    starts.push(macho::Start { path: program.path.clone(), file });
                }
                _ => {
                    let arch =
                        target.arch.map_or("this processor".to_owned(), |arch| arch.to_string());
                    let program = program.path.clone();
                    return Err(BundleError::NoCode { program, arch });
                }
            }
        }
        let cpu = cpu.unwrap_or(Cpu::ARM64);
        let executable_dir = programs
            .first()
            .and_then(|program| program.path.parent())
            .map(Path::to_owned)
            .unwrap_or_default();
        let walk = macho::Walk::new(cpu);
        Ok(Self::MachO { cpu, starts, walk, executable_dir, dirs: Vec::new(), copied: Vec::new() })
    }

    pub fn is_macos(&self) -> bool {
        matches!(self, Self::MachO { .. })
    }

    /// The variable of the run environment whose directories the loader
    /// searches for these libraries.
    pub fn library_variable(&self) -> &'static str {
        if self.is_macos() { bundle::MACOS_LIBRARY_PATH } else { bundle::LIBRARY_PATH }
    }

    /// The frameworks the walk found, for macOS.
    pub fn frameworks(&self) -> &[FoundFramework] {
        match self {
            Self::Elf { .. } => &[],
            Self::MachO { walk, .. } => &walk.frameworks,
        }
    }

    pub fn found(&self) -> &[bundle::Found] {
        match self {
            Self::Elf { walk, .. } => &walk.libraries,
            Self::MachO { walk, .. } => &walk.libraries,
        }
    }

    pub fn system(&self) -> &BTreeSet<String> {
        match self {
            Self::Elf { walk, .. } => &walk.system,
            Self::MachO { walk, .. } => &walk.system,
        }
    }

    /// What is loaded weakly and was found nowhere.
    pub fn absent(&self) -> &BTreeSet<String> {
        static NONE: BTreeSet<String> = BTreeSet::new();
        match self {
            Self::Elf { .. } => &NONE,
            Self::MachO { walk, .. } => &walk.absent,
        }
    }

    /// Finds what the programs load, in `run_paths` and in `library_path`,
    /// the value of [`Self::library_variable`] in the run environment.
    pub fn walk_programs(
        &mut self,
        run_paths: &[PathBuf],
        library_path: Option<&str>,
    ) -> Result<(), BundleError> {
        match self {
            Self::Elf { starts, walk, defaults, dirs, .. } => {
                let is_system_dir = |dir: &Path| defaults.is_lib_dir(dir);
                *dirs = bundle::library_dirs(run_paths, library_path, &is_system_dir);
                walk.add(starts, dirs, &is_system_dir, &mut MachineFiles);
            }
            Self::MachO { starts, walk, executable_dir, dirs, .. } => {
                *dirs = bundle::library_dirs(&[], library_path, &is_macos_system_dir);
                walk.add(starts, executable_dir, dirs, &mut MachineFiles)?;
            }
        }
        Ok(())
    }

    /// The libraries to name when the programs are linked again for the
    /// bundle, by program file name, if they are: they find their
    /// libraries elsewhere than in the bundle as they are.
    pub fn relinking(&self, run_paths: &[PathBuf]) -> Option<BTreeMap<String, Vec<PathBuf>>> {
        let has_starts = match self {
            Self::Elf { starts, .. } => !starts.is_empty(),
            Self::MachO { starts, .. } => !starts.is_empty(),
        };
        let loads_none = self.found().is_empty() && self.frameworks().is_empty();
        if !has_starts || (run_paths.is_empty() && loads_none) {
            return None;
        }
        Some(match self {
            Self::Elf { starts, walk, .. } => starts
                .iter()
                .map(|start| {
                    let reached = walk.reached_from(&start.path);
                    let paths = reached.iter().map(|found| found.path.clone()).collect();
                    (file_name(&start.path), paths)
                })
                .collect(),
            Self::MachO { .. } => BTreeMap::new(),
        })
    }

    /// Notes `file`, copied to `place` in the bundle, if it is a file that
    /// loads libraries as the programs do.
    pub fn copied(&mut self, place: String, file: PathBuf) {
        match self {
            Self::Elf { starts, copied, .. } => {
                if let Some(first) = starts.first()
                    && let Ok(Some(dynamic)) = dynamic(&file)
                    && dynamic.fits(&first.dynamic)
                {
                    copied.push(elf::Start { path: file, dynamic });
                }
            }
            Self::MachO { cpu, copied, .. } => {
                if let Ok(Some(object)) = mach_o(&file)
                    && object.image(*cpu).is_some()
                {
                    copied.push((place, macho::Start { path: file, file: object }));
                }
            }
        }
    }

    /// Finds what the copied files load, where [`Self::walk_programs`] looked.
    pub fn walk_copies(&mut self) -> Result<(), BundleError> {
        match self {
            Self::Elf { walk, defaults, dirs, copied, .. } => {
                let is_system_dir = |dir: &Path| defaults.is_lib_dir(dir);
                walk.add(copied, dirs, &is_system_dir, &mut MachineFiles);
            }
            Self::MachO { walk, executable_dir, dirs, copied, .. } => {
                let starts: Vec<macho::Start> =
                    copied.iter().map(|(_, start)| start.clone()).collect();
                walk.add(&starts, executable_dir, dirs, &mut MachineFiles)?;
            }
        }
        Ok(())
    }

    /// For macOS, what each file of the bundle by place needs changed:
    /// `programs`, as the bundle has them, the copied files and the
    /// libraries. Nothing for the others.
    pub fn changes(
        &self,
        programs: &[Executable],
    ) -> Result<BTreeMap<String, Change>, BundleError> {
        let Self::MachO { starts, walk, copied, .. } = self else { return Ok(BTreeMap::new()) };
        let mut relinked = Vec::new();
        for program in programs {
            let name = file_name(&program.path);
            let start = starts.iter().find(|start| file_name(&start.path) == name);
            if let (Some(start), Some(file)) = (start, mach_o(&program.path)?) {
                relinked.push((format!("{}/{name}", bundle::BIN_DIR), file, start.path.clone()));
            }
        }
        let mut placed: Vec<Placed<'_>> = relinked
            .iter()
            .map(|(place, file, walked)| Placed { place: place.clone(), file, walked })
            .collect();
        placed.extend(copied.iter().map(|(place, start)| Placed {
            place: place.clone(),
            file: &start.file,
            walked: &start.path,
        }));
        Ok(walk.changes(&placed))
    }
}

fn is_macos_system_dir(dir: &Path) -> bool {
    macho::is_system(&format!("{}/", dir.display()))
}

/// The last part of `path`, as the bundle names the file.
pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn request(package: &str, from: &str, to: &str, source: &Path) -> CopyRequest {
        CopyRequest {
            package: package.to_owned(),
            from: CopySource::try_from(from.to_owned()).unwrap(),
            to: BundlePath::try_from(to.to_owned()).unwrap(),
            source: source.to_owned(),
        }
    }

    #[test]
    fn nothing_is_placed_outside_the_bundle_whoever_names_it() {
        let root = TestDir::new("bundle-outside");
        let library = root.join("libfoo.so");
        fsx::write(&library, "elf").unwrap();
        let mut contents = Contents::default();
        let error = contents.library("../../../escaped", &library).unwrap_err().to_string();
        assert_eq!(
            error,
            format!(
                "the library {} would be `lib/../../../escaped` in the bundle, which is not a \
                 path inside it\n  a path in the bundle is relative and has no empty part, \
                 `.` or `..`; rename what gives it that name",
                library.display()
            )
        );
        assert!(contents.program("", &library).is_err());
        assert!(contents.script("/etc/profile", String::new()).is_err());
        assert!(contents.is_empty());
        contents.library("libfoo.so.1", &library).unwrap();
        contents.write(&root.join("bundle")).unwrap();
        assert!(root.join("bundle/lib/libfoo.so.1").is_file());
    }

    #[test]
    fn directories_are_copied_whole_and_links_inside_them_as_what_they_lead_to() {
        let dir = TestDir::new("bundle-copy-tree");
        let tree = dir.join("config");
        fs::create_dir_all(tree.join("b")).unwrap();
        fs::write(tree.join("b/z.conf"), "z").unwrap();
        fs::write(tree.join("a.conf"), "a").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("b/z.conf", tree.join("link.conf")).unwrap();
        let mut contents = Contents::default();
        contents.copy(&request("app", "config", "share/config", &tree)).unwrap();
        let places: Vec<&String> = contents.files.keys().collect();
        let mut expected = vec!["share/config/a.conf", "share/config/b/z.conf"];
        if cfg!(unix) {
            expected.push("share/config/link.conf");
        }
        assert_eq!(places, expected);

        let out = dir.join("bundle");
        fs::create_dir_all(out.join("old")).unwrap();
        contents.script("app", "#!/bin/sh\n".to_owned()).unwrap();
        contents.write(&out).unwrap();
        assert!(!out.join("old").exists(), "the bundle is written anew");
        assert_eq!(fs::read_to_string(out.join("share/config/b/z.conf")).unwrap(), "z");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let link = out.join("share/config/link.conf");
            assert!(!fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(fs::read_to_string(link).unwrap(), "z");
            let mode = fs::metadata(out.join("app")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_copied_tree_is_refused() {
        let dir = TestDir::new("bundle-copy-link");
        let tree = dir.join("config");
        fs::create_dir_all(&tree).unwrap();
        std::os::unix::fs::symlink("../../secret", tree.join("x")).unwrap();
        let error = Contents::default().copy(&request("low", "config", "c", &tree)).unwrap_err();
        let message = error.to_string();
        assert!(message.starts_with("[[bundle.copy]] of package `low` copies "), "{message}");
        assert!(message.contains("a symbolic link to ../../secret, which leads out of `config`"));
    }

    #[test]
    fn files_that_differ_cannot_share_a_place() {
        let dir = TestDir::new("bundle-copy-conflict");
        fs::create_dir_all(&dir).unwrap();
        for (name, text) in [("one", "1"), ("same", "1"), ("two", "2")] {
            fs::write(dir.join(name), text).unwrap();
        }
        let mut contents = Contents::default();
        contents.copy(&request("a", "one", "etc/x", &dir.join("one"))).unwrap();
        contents.copy(&request("b", "same", "etc/x", &dir.join("same"))).unwrap();
        let error = contents.copy(&request("c", "two", "etc/x", &dir.join("two")));
        let message = error.unwrap_err().to_string();
        assert!(
            message.starts_with("two different files would be `etc/x` in the bundle: ")
                && message.contains("from `one` of package `a` and ")
                && message.contains("from `two` of package `c`"),
            "{message}"
        );
        let error = contents.copy(&request("d", "two", "etc/x/y", &dir.join("two")));
        let message = error.unwrap_err().to_string();
        assert!(message.starts_with("`etc/x` in the bundle would be a file, "), "{message}");
        let error = contents.copy(&request("d", "two", "etc", &dir.join("two")));
        assert!(error.unwrap_err().to_string().starts_with("`etc` in the bundle would be a file"));
        let error = contents.copy(&request("e", "nothing", "n", &dir.join("nothing")));
        assert!(
            error.unwrap_err().to_string().contains("copies from `nothing`, which does not exist")
        );
    }

    #[test]
    fn a_variable_names_the_first_of_its_directories() {
        let variables: BTreeMap<String, String> =
            [("QT_PLUGIN_PATH".to_owned(), ":/c/plugins:/home/me/plugins".to_owned())].into();
        let from = CopySource::try_from("${env:QT_PLUGIN_PATH}/platforms".to_owned()).unwrap();
        let (source, several) = source_of("app", Path::new("/p"), &from, &variables).unwrap();
        assert_eq!(source, Path::new("/c/plugins/platforms"));
        assert!(several);
        let from = CopySource::try_from("${env:HOME}".to_owned()).unwrap();
        let error = source_of("app", Path::new("/p"), &from, &variables).unwrap_err().to_string();
        assert!(
            error.contains(
                "copies from `${env:HOME}`, but no program that fracht starts gets `HOME`"
            )
        );
        let from = CopySource::try_from("config".to_owned()).unwrap();
        assert_eq!(
            source_of("app", Path::new("/p"), &from, &variables).unwrap().0,
            Path::new("/p/config")
        );
    }
}
