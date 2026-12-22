//! Reads what programs load and writes the bundle: `bin/`, `lib/`, what
//! `[[bundle.copy]]` names and the start scripts.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fracht_core::bundle::{self, BundlePath, CopySource};
use fracht_core::elf::{self, Dynamic, ElfError, Files};

use crate::fsx::{self, IoError, error};

/// Symbolic links followed one after another before fracht gives up, as the
/// system does.
const MAX_LINKS: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("cannot bundle {}: {source}", path.display())]
    Unreadable { path: PathBuf, source: ElfError },
    #[error(
        "cannot bundle {}: it is no ELF file, and fracht bundles shared libraries for Linux only so far\n  \
         it is linked with shared libraries from {dirs}; on this system a bundle can hold only \
         programs that load no shared library but the system's",
        program.display()
    )]
    LinuxOnly { program: PathBuf, dirs: String },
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
    Copy { package: String, from: CopySource, path: PathBuf },
    Script(String),
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Program(name) => write!(f, "the program `{name}`"),
            Self::Library(path) => write!(f, "the library {}", path.display()),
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

/// The machine's files, as the walk reads them.
pub struct MachineFiles;

impl Files for MachineFiles {
    fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
        fs::read(path).ok()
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
    File { path: PathBuf, executable: bool },
    Text { text: String, executable: bool },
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

    pub fn script(&mut self, program: &str, text: String) -> Result<(), BundleError> {
        let content = Content::Text { text, executable: true };
        self.add(program.to_owned(), content, Owner::Script(program.to_owned()))
    }

    /// Adds the file or directory of `request`, a directory with
    /// everything below it in sorted order. Returns the files it added.
    pub fn copy(&mut self, request: &CopyRequest) -> Result<Vec<PathBuf>, BundleError> {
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
            self.add(place, Content::File { path: path.clone(), executable }, owner)?;
            added.push(path);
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
        })
    };
    Ok(bytes(a)? == bytes(b)?)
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
