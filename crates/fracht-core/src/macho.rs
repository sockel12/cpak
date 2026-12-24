//! Mach-O files, read from their bytes: what a program or library for
//! macOS loads, where it looks for it and what it is called; the walk from
//! the programs to the libraries they load; and how the copies in a bundle
//! are changed to load each other. Nothing here asks `otool` or dyld.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::bundle::{self, Files, Found, FoundFramework, is_file_name};
use crate::compiler::Invocation;
use crate::target::Arch;

const MH_MAGIC: u32 = 0xfeed_face;
const MH_MAGIC_64: u32 = 0xfeed_facf;
const MH_CIGAM: u32 = 0xcefa_edfe;
const MH_CIGAM_64: u32 = 0xcffa_edfe;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;
const MH_EXECUTE: u32 = 2;
const MH_DYLIB: u32 = 6;
const MH_BUNDLE: u32 = 8;
const HEADER_SIZE: u64 = 32;
const LC_REQ_DYLD: u32 = 0x8000_0000;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_ID_DYLIB: u32 = 0xd;
const LC_LOAD_WEAK_DYLIB: u32 = 0x18 | LC_REQ_DYLD;
const LC_RPATH: u32 = 0x1c | LC_REQ_DYLD;
const LC_REEXPORT_DYLIB: u32 = 0x1f | LC_REQ_DYLD;
const LC_LAZY_LOAD_DYLIB: u32 = 0x20;
const LC_LOAD_UPWARD_DYLIB: u32 = 0x23 | LC_REQ_DYLD;
const LC_VERSION_MIN_MACOSX: u32 = 0x24;
const LC_BUILD_VERSION: u32 = 0x32;
/// The fixed fields of `dylib_command` and `rpath_command`, before their names.
const DYLIB_FIELDS: u32 = 24;
const RPATH_FIELDS: u32 = 12;
const PLATFORM_MACOS: u32 = 1;
const CPU_ARCH_ABI64: u32 = 0x0100_0000;
const CPU_TYPE_X86_64: u32 = 7 | CPU_ARCH_ABI64;
const CPU_TYPE_ARM64: u32 = 12 | CPU_ARCH_ABI64;
const CPU_SUBTYPE_X86_64_ALL: u32 = 3;
const CPU_SUBTYPE_FEATURES: u32 = 0xff00_0000;

pub const INSTALL_NAME_TOOL: &str = "install_name_tool";
pub const CODESIGN: &str = "codesign";
/// The tools that change and sign the copies in a bundle, which come with
/// the Xcode command line tools as the compiler does.
pub const TOOLS: [&str; 2] = [INSTALL_NAME_TOOL, CODESIGN];

/// Where the libraries of macOS are, which exist only in the dyld shared
/// cache and not as files.
const SYSTEM_PREFIXES: [&str; 3] = ["/usr/lib/", "/System/", "/Library/Apple/"];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum MachOError {
    #[error("it is not a Mach-O file")]
    NotMachO,
    #[error("it is a Mach-O file that cannot be read: {0}")]
    Malformed(&'static str),
}

/// A processor, as Mach-O names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cpu {
    pub kind: u32,
    /// Without the bits for features, such as pointer authentication.
    pub subtype: u32,
}

impl Cpu {
    pub const ARM64: Cpu = Cpu { kind: CPU_TYPE_ARM64, subtype: 0 };
    pub const X86_64: Cpu = Cpu { kind: CPU_TYPE_X86_64, subtype: CPU_SUBTYPE_X86_64_ALL };

    /// The processor of `arch`, if macOS runs on it.
    pub fn of(arch: Arch) -> Option<Cpu> {
        match arch {
            Arch::Aarch64 => Some(Self::ARM64),
            Arch::X86_64 => Some(Self::X86_64),
            Arch::X86 | Arch::Arm => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Program,
    Library,
    /// A file that only `dlopen` loads, such as a plugin.
    Bundle,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadKind {
    Normal,
    /// The program starts without it.
    Weak,
    /// Its symbols are those of the file that loads it.
    Reexport,
    Lazy,
    Upward,
}

/// A library that a file loads, by the name the file has for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Load {
    pub name: String,
    pub kind: LoadKind,
}

/// A version of macOS, as Mach-O encodes it: `xxxx.yy.zz` in nibbles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MacosVersion(pub u32);

impl fmt::Display for MacosVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (major, minor, patch) = (self.0 >> 16, (self.0 >> 8) & 0xff, self.0 & 0xff);
        write!(f, "{major}.{minor}")?;
        if patch != 0 {
            write!(f, ".{patch}")?;
        }
        Ok(())
    }
}

/// The code of one processor: what it loads and where it looks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub cpu: Cpu,
    pub kind: FileKind,
    /// The install name of a library: the name others load it by.
    pub id: Option<String>,
    pub loads: Vec<Load>,
    /// `LC_RPATH`, in order, as written.
    pub rpaths: Vec<String>,
    /// The oldest macOS it starts on.
    pub min_macos: Option<MacosVersion>,
}

/// A thin file, with one image, or a universal one, with one per processor.
/// 32-bit code, which macOS no longer runs, is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachO {
    pub universal: bool,
    pub images: Vec<Image>,
}

impl MachO {
    /// The image for `cpu`: one of the same subtype, or else one of the same kind.
    pub fn image(&self, cpu: Cpu) -> Option<&Image> {
        let same = |image: &&Image| image.cpu.kind == cpu.kind;
        let exact = self.images.iter().filter(same).find(|image| image.cpu.subtype == cpu.subtype);
        exact.or_else(|| self.images.iter().find(same))
    }
}

pub fn is_mach_o(bytes: &[u8]) -> bool {
    matches!(be_u32(bytes, 0), Ok(FAT_MAGIC | FAT_MAGIC_64))
        || matches!(le_u32(bytes, 0), Ok(MH_MAGIC | MH_MAGIC_64 | MH_CIGAM | MH_CIGAM_64))
}

pub fn read(bytes: &[u8]) -> Result<MachO, MachOError> {
    if !is_mach_o(bytes) {
        return Err(MachOError::NotMachO);
    }
    let magic = be_u32(bytes, 0)?;
    if magic == FAT_MAGIC || magic == FAT_MAGIC_64 {
        return universal(bytes, magic == FAT_MAGIC_64);
    }
    let images = match le_u32(bytes, 0)? {
        MH_MAGIC_64 => vec![thin(bytes)?],
        _ => Vec::new(),
    };
    Ok(MachO { universal: false, images })
}

fn universal(bytes: &[u8], wide: bool) -> Result<MachO, MachOError> {
    let count = be_u32(bytes, 4)?;
    let entry_size: u64 = if wide { 32 } else { 20 };
    let mut images = Vec::new();
    for index in 0..u64::from(count) {
        let at = index
            .checked_mul(entry_size)
            .and_then(|offset| offset.checked_add(8))
            .ok_or(MachOError::Malformed("its table of slices lies beyond any file"))?;
        let kind = be_u32(bytes, at)?;
        let (offset, size) = if wide {
            (be_u64(bytes, plus(at, 8)?)?, be_u64(bytes, plus(at, 16)?)?)
        } else {
            (u64::from(be_u32(bytes, plus(at, 8)?)?), u64::from(be_u32(bytes, plus(at, 12)?)?))
        };
        let slice = range(bytes, offset, plus(offset, size)?)
            .ok_or(MachOError::Malformed("a slice lies beyond the end of the file"))?;
        if kind & CPU_ARCH_ABI64 == 0 {
            continue;
        }
        if le_u32(slice, 0)? != MH_MAGIC_64 {
            return Err(MachOError::Malformed("a slice for a 64-bit processor is no 64-bit file"));
        }
        images.push(thin(slice)?);
    }
    Ok(MachO { universal: true, images })
}

fn thin(bytes: &[u8]) -> Result<Image, MachOError> {
    let cpu = Cpu { kind: le_u32(bytes, 4)?, subtype: le_u32(bytes, 8)? & !CPU_SUBTYPE_FEATURES };
    let kind = match le_u32(bytes, 12)? {
        MH_EXECUTE => FileKind::Program,
        MH_DYLIB => FileKind::Library,
        MH_BUNDLE => FileKind::Bundle,
        _ => FileKind::Other,
    };
    let count = le_u32(bytes, 16)?;
    let size = le_u32(bytes, 20)?;
    let end = plus(HEADER_SIZE, u64::from(size))?;
    if range(bytes, HEADER_SIZE, end).is_none() {
        return Err(MachOError::Malformed("its load commands run past its end"));
    }
    if u64::from(count) * 8 > u64::from(size) {
        return Err(MachOError::Malformed("it has more load commands than room for them"));
    }
    let mut image =
        Image { cpu, kind, id: None, loads: Vec::new(), rpaths: Vec::new(), min_macos: None };
    let mut at = HEADER_SIZE;
    for _ in 0..count {
        let command_size = le_u32(bytes, plus(at, 4)?)?;
        if command_size < 8 {
            return Err(MachOError::Malformed("a load command is shorter than its header"));
        }
        let next = plus(at, u64::from(command_size))?;
        let command = range(bytes, at, next)
            .filter(|_| next <= end)
            .ok_or(MachOError::Malformed("a load command runs past the load commands"))?;
        let load = |kind| -> Result<Load, MachOError> {
            Ok(Load { name: name(command, DYLIB_FIELDS)?, kind })
        };
        match le_u32(command, 0)? {
            LC_ID_DYLIB => image.id = Some(name(command, DYLIB_FIELDS)?),
            LC_LOAD_DYLIB => image.loads.push(load(LoadKind::Normal)?),
            LC_LOAD_WEAK_DYLIB => image.loads.push(load(LoadKind::Weak)?),
            LC_REEXPORT_DYLIB => image.loads.push(load(LoadKind::Reexport)?),
            LC_LAZY_LOAD_DYLIB => image.loads.push(load(LoadKind::Lazy)?),
            LC_LOAD_UPWARD_DYLIB => image.loads.push(load(LoadKind::Upward)?),
            LC_RPATH => image.rpaths.push(name(command, RPATH_FIELDS)?),
            LC_BUILD_VERSION if le_u32(command, 8)? == PLATFORM_MACOS => {
                image.min_macos = Some(MacosVersion(le_u32(command, 12)?));
            }
            LC_VERSION_MIN_MACOSX => image.min_macos = Some(MacosVersion(le_u32(command, 8)?)),
            _ => {}
        }
        at = next;
    }
    Ok(image)
}

/// The string that the field after the command's header points to, which
/// must lie after the command's fixed fields and end inside it.
fn name(command: &[u8], fields: u32) -> Result<String, MachOError> {
    let offset = le_u32(command, 8)?;
    if offset < fields {
        return Err(MachOError::Malformed("a name overlaps the fields of its load command"));
    }
    let rest = usize::try_from(offset)
        .ok()
        .and_then(|offset| command.get(offset..))
        .ok_or(MachOError::Malformed("a name lies outside its load command"))?;
    let length = rest
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(MachOError::Malformed("a name is not terminated inside its load command"))?;
    Ok(String::from_utf8_lossy(&rest[..length]).into_owned())
}

fn plus(base: u64, offset: u64) -> Result<u64, MachOError> {
    base.checked_add(offset).ok_or(MachOError::Malformed("an offset is too large"))
}

fn range(bytes: &[u8], start: u64, end: u64) -> Option<&[u8]> {
    bytes.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
}

fn field<const N: usize>(bytes: &[u8], at: u64) -> Result<[u8; N], MachOError> {
    let slice = plus(at, N as u64)
        .ok()
        .and_then(|end| range(bytes, at, end))
        .ok_or(MachOError::Malformed("it ends early"))?;
    let mut field = [0; N];
    field.copy_from_slice(slice);
    Ok(field)
}

fn le_u32(bytes: &[u8], at: u64) -> Result<u32, MachOError> {
    field(bytes, at).map(u32::from_le_bytes)
}

fn be_u32(bytes: &[u8], at: u64) -> Result<u32, MachOError> {
    field(bytes, at).map(u32::from_be_bytes)
}

fn be_u64(bytes: &[u8], at: u64) -> Result<u64, MachOError> {
    field(bytes, at).map(u64::from_be_bytes)
}

/// Whether `path` is where macOS keeps its own libraries and frameworks.
pub fn is_system(path: &str) -> bool {
    SYSTEM_PREFIXES.iter().any(|prefix| path.starts_with(prefix))
}

/// Whether the install name is a framework's, such as
/// `/opt/qt/lib/QtCore.framework/Versions/A/QtCore`.
pub fn is_framework(name: &str) -> bool {
    name.split('/').any(is_framework_dir)
}

/// A framework's binary, split from the path or the name that loads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameworkBinary {
    /// The path up to and including `<name>.framework`.
    pub dir: String,
    /// `QtCore` for `QtCore.framework`.
    pub name: String,
    /// `A` for `…/Versions/A/QtCore`; none for `…/QtCore.framework/QtCore`.
    pub version: Option<String>,
}

/// `path`, an install name or a path with `@rpath/`, `@loader_path/` or
/// `@executable_path/` in front, as the binary of a framework: the last
/// `<name>.framework` in it, followed by `<name>` or by `Versions/<version>/<name>`.
pub fn framework_binary(path: &str) -> Option<FrameworkBinary> {
    let parts: Vec<&str> = path.split('/').collect();
    let at = parts.iter().rposition(|part| is_framework_dir(part))?;
    let name = parts[at].strip_suffix(".framework")?;
    if !is_file_name(name) {
        return None;
    }
    let version = match &parts[at + 1..] {
        [leaf] if *leaf == name => None,
        ["Versions", version, leaf] if *leaf == name && is_file_name(version) => {
            Some((*version).to_owned())
        }
        _ => return None,
    };
    Some(FrameworkBinary { dir: parts[..=at].join("/"), name: name.to_owned(), version })
}

fn is_framework_dir(part: &str) -> bool {
    part.len() > ".framework".len() && part.ends_with(".framework")
}

/// How a note names a library: by its file, or a framework by its directory.
pub fn shown(name: &str) -> String {
    let mut parts = name.split('/');
    if let Some(framework) = parts.clone().find(|part| part.ends_with(".framework")) {
        return framework.to_owned();
    }
    parts.next_back().filter(|leaf| !leaf.is_empty()).unwrap_or(name).to_owned()
}

/// A directory of `LC_RPATH`, or an install name, with `@loader_path` and
/// `@executable_path` resolved. Others, such as relative paths, are not followed.
fn expanded(path: &str, loader_dir: &Path, executable_dir: &Path) -> Option<PathBuf> {
    let below = |dir: &Path, rest: &str| match rest {
        "" => Some(dir.to_owned()),
        rest => rest.strip_prefix('/').map(|rest| dir.join(rest)),
    };
    if let Some(rest) = path.strip_prefix("@loader_path") {
        below(loader_dir, rest)
    } else if let Some(rest) = path.strip_prefix("@executable_path") {
        below(executable_dir, rest)
    } else {
        path.starts_with('/').then(|| PathBuf::from(path))
    }
}

/// A file the walk starts from: a program, or a file that `[[bundle.copy]]` copies.
#[derive(Clone, Debug)]
pub struct Start {
    pub path: PathBuf,
    pub file: MachO,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WalkError {
    #[error(
        "{} loads {name}, which is found nowhere\n  {}; it is no library of macOS, so \
         the program starts neither here nor on another Mac without it: install it, or \
         link with it where it is",
        by.display(),
        looked_for(looked)
    )]
    NotFound { by: PathBuf, name: String, looked: Vec<PathBuf> },
    #[error(
        "{} loads the framework {name}, which is no framework that fracht can bundle\n  \
         its binary must be `<Name>.framework/Versions/<version>/<Name>` or \
         `<Name>.framework/<Name>`, not outside the directory it is loaded through",
        by.display()
    )]
    Framework { by: PathBuf, name: String },
    #[error("{} loads {}, but {source}", by.display(), path.display())]
    Unreadable { by: PathBuf, path: PathBuf, source: MachOError },
}

fn looked_for(looked: &[PathBuf]) -> String {
    if looked.is_empty() {
        return "fracht follows absolute install names and those that start with @rpath/, \
                @loader_path/ or @executable_path/"
            .to_owned();
    }
    let paths: Vec<String> = looked.iter().map(|path| path.display().to_string()).collect();
    format!("fracht looked for {}", paths.join(", "))
}

#[derive(Clone, Copy, Debug)]
enum Loaded {
    Library(usize),
    Framework(usize),
}

/// What a file of the bundle loads.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    Library(&'a Found),
    Framework(&'a FoundFramework),
}

enum Resolution {
    System,
    Found { path: PathBuf, file: MachO, image: Image },
    Missing(Vec<PathBuf>),
    Unreadable { path: PathBuf, source: MachOError },
}

/// The libraries that files for one processor load, found where dyld would
/// find them when `fracht run` starts the programs, and the names left to
/// the system.
#[derive(Clone, Debug)]
pub struct Walk {
    cpu: Cpu,
    /// In the order they were found.
    pub libraries: Vec<Found>,
    /// The file of each of `libraries`.
    pub files: Vec<MachO>,
    /// The frameworks, in the order they were found.
    pub frameworks: Vec<FoundFramework>,
    /// The file of each of `frameworks`.
    pub framework_files: Vec<MachO>,
    /// For each start and found library or framework binary by path: the
    /// names it loads that are among those found, with the index there.
    loads: BTreeMap<PathBuf, Vec<(String, Loaded)>>,
    /// How the notes name what is left to the system, sorted.
    pub system: BTreeSet<String>,
    /// The same for what is loaded weakly and found nowhere.
    pub absent: BTreeSet<String>,
}

impl Walk {
    pub fn new(cpu: Cpu) -> Self {
        Self {
            cpu,
            libraries: Vec::new(),
            files: Vec::new(),
            frameworks: Vec::new(),
            framework_files: Vec::new(),
            loads: BTreeMap::new(),
            system: BTreeSet::new(),
            absent: BTreeSet::new(),
        }
    }

    /// Follows what `starts` load. A name is looked for by its last part in
    /// `library_path`, then as dyld resolves it: `@rpath/` in the run paths
    /// of the file and of those that loaded it, `@loader_path/` beside the
    /// file, `@executable_path/` in `executable_dir`. The system's libraries
    /// are never read, and a weak library found nowhere is left to the
    /// machine. Libraries found by an earlier call are not looked for again.
    pub fn add(
        &mut self,
        starts: &[Start],
        executable_dir: &Path,
        library_path: &[PathBuf],
        files: &mut dyn Files,
    ) -> Result<(), WalkError> {
        let mut queue: VecDeque<(PathBuf, Image, Vec<PathBuf>)> = starts
            .iter()
            .filter_map(|start| {
                let image = start.file.image(self.cpu)?;
                Some((start.path.clone(), image.clone(), Vec::new()))
            })
            .collect();
        while let Some((path, image, inherited)) = queue.pop_front() {
            if self.loads.contains_key(&path) {
                continue;
            }
            let dir = path.parent().map(Path::to_owned).unwrap_or_default();
            let mut chain: Vec<PathBuf> = image
                .rpaths
                .iter()
                .filter_map(|rpath| expanded(rpath, &dir, executable_dir))
                .collect();
            chain.extend(inherited);
            let mut loads = Vec::new();
            for load in &image.loads {
                let name = &load.name;
                if is_system(name) {
                    self.system.insert(shown(name));
                    continue;
                }
                let framework = is_framework(name);
                if framework && framework_binary(name).is_none() {
                    return Err(WalkError::Framework { by: path, name: name.clone() });
                }
                let resolution =
                    self.resolve(name, &dir, executable_dir, &chain, library_path, files);
                match resolution {
                    Resolution::System => {
                        self.system.insert(shown(name));
                    }
                    Resolution::Missing(_) if load.kind == LoadKind::Weak => {
                        self.absent.insert(shown(name));
                    }
                    Resolution::Unreadable { path: unreadable, source } => {
                        return Err(WalkError::Unreadable { by: path, path: unreadable, source });
                    }
                    Resolution::Missing(looked) => {
                        return Err(WalkError::NotFound { by: path, name: name.clone(), looked });
                    }
                    Resolution::Found { path: found, file, image: library } if framework => {
                        let real = files.canonical(&found).unwrap_or_else(|| found.clone());
                        let wanted = framework_binary(name).map(|binary| binary.name);
                        let binary = real.to_str().and_then(framework_binary);
                        let Some(binary) =
                            binary.filter(|binary| Some(&binary.name) == wanted.as_ref())
                        else {
                            return Err(WalkError::Framework { by: path, name: name.clone() });
                        };
                        let known = self.frameworks.iter().position(|known| known.path == real);
                        let index = known.unwrap_or(self.frameworks.len());
                        if known.is_none() {
                            self.frameworks.push(FoundFramework {
                                name: binary.name,
                                version: binary.version,
                                dir: PathBuf::from(binary.dir),
                                path: real.clone(),
                            });
                            self.framework_files.push(file);
                            queue.push_back((real, library, chain.clone()));
                        }
                        loads.push((name.clone(), Loaded::Framework(index)));
                    }
                    Resolution::Found { path: found, file, image: library } => {
                        if let Some(index) = self.libraries.iter().position(|l| l.path == found) {
                            loads.push((name.clone(), Loaded::Library(index)));
                            continue;
                        }
                        let own = library.id.as_deref().map(shown).filter(|id| is_file_name(id));
                        let leaf =
                            found.file_name().map(|leaf| leaf.to_string_lossy().into_owned());
                        let Some(file_name) = own.or(leaf) else { continue };
                        self.libraries.push(Found { file_name, path: found.clone() });
                        self.files.push(file);
                        loads.push((name.clone(), Loaded::Library(self.libraries.len() - 1)));
                        queue.push_back((found, library, chain.clone()));
                    }
                }
            }
            self.loads.insert(path, loads);
        }
        let found: BTreeSet<&str> =
            self.libraries.iter().map(|library| library.file_name.as_str()).collect();
        self.system.retain(|name| !found.contains(name.as_str()));
        self.absent.retain(|name| !found.contains(name.as_str()));
        Ok(())
    }

    fn resolve(
        &self,
        name: &str,
        loader_dir: &Path,
        executable_dir: &Path,
        chain: &[PathBuf],
        library_path: &[PathBuf],
        files: &mut dyn Files,
    ) -> Resolution {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let leaf = name.rsplit('/').next().filter(|leaf| is_file_name(leaf));
        // dyld searches DYLD_FRAMEWORK_PATH for a framework, which fracht does not read.
        if let Some(leaf) = leaf.filter(|_| !is_framework(name)) {
            candidates.extend(library_path.iter().map(|dir| dir.join(leaf)));
        }
        if let Some(rest) = name.strip_prefix("@rpath/") {
            candidates.extend(chain.iter().map(|dir| dir.join(rest)));
        } else if let Some(path) = expanded(name, loader_dir, executable_dir) {
            candidates.push(path);
        }
        for candidate in &candidates {
            if is_system(&candidate.to_string_lossy()) {
                return Resolution::System;
            }
            let Some(bytes) = files.read(candidate) else { continue };
            let file = match read(&bytes) {
                Ok(file) => file,
                Err(MachOError::NotMachO) => continue,
                Err(source) => return Resolution::Unreadable { path: candidate.clone(), source },
            };
            if let Some(image) = file.image(self.cpu).cloned() {
                return Resolution::Found { path: candidate.clone(), file, image };
            }
        }
        Resolution::Missing(candidates)
    }

    /// What the file at `path`, a start or a library or framework found,
    /// loads of `libraries` and `frameworks`: the name it has for each, and
    /// which one it is.
    pub fn loads_of(&self, path: &Path) -> impl Iterator<Item = (&str, Target<'_>)> {
        let loads = self.loads.get(path).into_iter().flatten();
        loads.filter_map(|(name, loaded)| {
            let target = match loaded {
                Loaded::Library(index) => Target::Library(self.libraries.get(*index)?),
                Loaded::Framework(index) => Target::Framework(self.frameworks.get(*index)?),
            };
            Some((name.as_str(), target))
        })
    }
}

/// A Mach-O file of the bundle: its place there, its file, and the path
/// that the walk read it from.
pub struct Placed<'a> {
    pub place: String,
    pub file: &'a MachO,
    pub walked: &'a Path,
}

/// What a file of the bundle needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Empty for a file that stays as it is.
    pub edits: Vec<Edit>,
    /// The oldest macOS it starts on.
    pub min_macos: Option<MacosVersion>,
}

impl Walk {
    /// For each file of the bundle by place, `files` first and then the
    /// libraries of `lib/` and the binaries of `Frameworks/`: what makes it
    /// load them from there and look nowhere outside the bundle. A
    /// library's install name becomes `@rpath/<its file name>`, as fracht
    /// names the libraries it builds, and a framework's
    /// `@rpath/<Name>.framework/Versions/<version>/<Name>`.
    pub fn changes(&self, files: &[Placed<'_>]) -> BTreeMap<String, Change> {
        let mut changes = BTreeMap::new();
        let libraries = self.libraries.iter().zip(&self.files).map(|(library, file)| {
            let id = format!("@rpath/{}", library.file_name);
            let place = format!("{}/{}", bundle::LIB_DIR, library.file_name);
            (Placed { place, file, walked: &library.path }, Some(id))
        });
        let frameworks =
            self.frameworks.iter().zip(&self.framework_files).map(|(framework, file)| {
                let placed = Placed { place: framework.place(), file, walked: &framework.path };
                (placed, Some(framework.id()))
            });
        let all = files.iter().map(|placed| {
            (Placed { place: placed.place.clone(), file: placed.file, walked: placed.walked }, None)
        });
        for (placed, id) in all.chain(libraries).chain(frameworks) {
            if changes.contains_key(&placed.place) {
                continue;
            }
            let renamed: Vec<(String, String)> = self
                .loads_of(placed.walked)
                .map(|(name, target)| {
                    let renamed = match target {
                        Target::Library(library) => load_name(&placed.place, &library.file_name),
                        Target::Framework(framework) => {
                            framework_load_name(&placed.place, framework)
                        }
                    };
                    (name.to_owned(), renamed)
                })
                .collect();
            let change = Change {
                edits: edits(placed.file, id.as_deref(), &renamed),
                min_macos: placed.file.image(self.cpu).and_then(|image| image.min_macos),
            };
            changes.insert(placed.place, change);
        }
        changes
    }
}

/// The name by which the file at `place` in the bundle loads `file_name`
/// of `lib/`: relative to the file, so that it holds whatever loads the file.
pub fn load_name(place: &str, file_name: &str) -> String {
    let dir: Vec<&str> = place.split('/').collect();
    let dir = &dir[..dir.len().saturating_sub(1)];
    if dir == [bundle::LIB_DIR] {
        return format!("@loader_path/{file_name}");
    }
    let up = "../".repeat(dir.len());
    format!("@loader_path/{up}{}/{file_name}", bundle::LIB_DIR)
}

/// The name by which the file at `place` in the bundle loads `framework`:
/// relative to the file, so that it holds whatever loads the file.
pub fn framework_load_name(place: &str, framework: &FoundFramework) -> String {
    let target = framework.place();
    let from: Vec<&str> = place.split('/').collect();
    let from = &from[..from.len().saturating_sub(1)];
    let to: Vec<&str> = target.split('/').collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = "../".repeat(from.len() - shared);
    format!("@loader_path/{up}{}", to[shared..].join("/"))
}

/// A change to a copy in the bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// The install name of a library.
    Id(String),
    /// A library loaded under another name.
    Change { from: String, to: String },
    /// A run path that points outside the bundle.
    DeleteRunPath(String),
}

/// What makes a copy of `file` in the bundle load its libraries from the
/// bundle and look nowhere else: `id` as its install name if it is a
/// library, each name of `changes` replaced, and its absolute run paths
/// removed. A run path that not every image of a universal file has stays,
/// since `install_name_tool` removes one only from all of them.
pub fn edits(file: &MachO, id: Option<&str>, changes: &[(String, String)]) -> Vec<Edit> {
    let mut edits = Vec::new();
    let libraries = file.images.iter().filter(|image| image.kind == FileKind::Library);
    if let Some(id) = id
        && libraries.clone().next().is_some()
        && libraries.clone().any(|image| image.id.as_deref() != Some(id))
    {
        edits.push(Edit::Id(id.to_owned()));
    }
    let mut changed = BTreeSet::new();
    for (from, to) in changes {
        if from != to && changed.insert(from) {
            edits.push(Edit::Change { from: from.clone(), to: to.clone() });
        }
    }
    let mut removed = BTreeSet::new();
    for rpath in file.images.first().map(|image| &image.rpaths).into_iter().flatten() {
        let everywhere = file.images.iter().all(|image| image.rpaths.contains(rpath));
        if rpath.starts_with('/') && everywhere && removed.insert(rpath) {
            edits.push(Edit::DeleteRunPath(rpath.clone()));
        }
    }
    edits
}

/// `install_name_tool` with `edits` for `file`.
pub fn install_name_tool(program: &Path, file: &Path, edits: &[Edit]) -> Invocation {
    let mut args = Vec::new();
    for edit in edits {
        match edit {
            Edit::Id(id) => args.extend(["-id".to_owned(), id.clone()]),
            Edit::Change { from, to } => {
                args.extend(["-change".to_owned(), from.clone(), to.clone()]);
            }
            Edit::DeleteRunPath(rpath) => args.extend(["-delete_rpath".to_owned(), rpath.clone()]),
        }
    }
    args.push(file.to_string_lossy().into_owned());
    Invocation { program: program.to_owned(), args }
}

/// Signs `file` anew, ad hoc: a changed file has lost its signature, and
/// Apple silicon does not run code without one.
pub fn codesign(program: &Path, file: &Path) -> Invocation {
    let args = ["--force", "--sign", "-"].map(str::to_owned);
    let mut args = args.to_vec();
    args.push(file.to_string_lossy().into_owned());
    Invocation { program: program.to_owned(), args }
}

/// Builds small Mach-O files for tests: a header and load commands.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    #[derive(Clone, Default)]
    pub(crate) struct Spec<'a> {
        pub kind: u32,
        pub cpu: Option<Cpu>,
        pub id: Option<&'a str>,
        pub loads: &'a [(&'a str, u32)],
        pub rpaths: &'a [&'a str],
        pub min_macos: Option<u32>,
    }

    pub(crate) fn library<'a>(id: &'a str, loads: &'a [(&'a str, u32)]) -> Spec<'a> {
        Spec { kind: MH_DYLIB, id: Some(id), loads, ..Spec::default() }
    }

    pub(crate) fn program<'a>(loads: &'a [(&'a str, u32)], rpaths: &'a [&'a str]) -> Spec<'a> {
        Spec { kind: MH_EXECUTE, loads, rpaths, ..Spec::default() }
    }

    pub(crate) fn normal(name: &str) -> (&str, u32) {
        (name, LC_LOAD_DYLIB)
    }

    pub(crate) fn weak(name: &str) -> (&str, u32) {
        (name, LC_LOAD_WEAK_DYLIB)
    }

    fn string_command(command: u32, fields: u32, text: &str) -> Vec<u8> {
        let size = (fields as usize + text.len() + 1).div_ceil(8) * 8;
        let mut bytes = Vec::new();
        bytes.extend(command.to_le_bytes());
        bytes.extend((size as u32).to_le_bytes());
        bytes.extend(fields.to_le_bytes());
        bytes.resize(fields as usize, 0);
        bytes.extend(text.as_bytes());
        bytes.resize(size, 0);
        bytes
    }

    pub(crate) fn build(spec: &Spec<'_>) -> Vec<u8> {
        let mut commands = Vec::new();
        if let Some(id) = spec.id {
            commands.push(string_command(LC_ID_DYLIB, DYLIB_FIELDS, id));
        }
        for (name, command) in spec.loads {
            commands.push(string_command(*command, DYLIB_FIELDS, name));
        }
        for rpath in spec.rpaths {
            commands.push(string_command(LC_RPATH, RPATH_FIELDS, rpath));
        }
        if let Some(version) = spec.min_macos {
            let mut command = Vec::new();
            for value in [LC_BUILD_VERSION, 24, PLATFORM_MACOS, version, version, 0] {
                command.extend(value.to_le_bytes());
            }
            commands.push(command);
        }
        let cpu = spec.cpu.unwrap_or(Cpu::ARM64);
        let size: usize = commands.iter().map(Vec::len).sum();
        let mut bytes = Vec::new();
        for value in [
            MH_MAGIC_64,
            cpu.kind,
            cpu.subtype,
            spec.kind,
            commands.len() as u32,
            size as u32,
            0,
            0,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(commands.concat());
        bytes
    }

    /// A universal file of `slices`, each with its processor.
    pub(crate) fn universal(slices: &[(Cpu, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(FAT_MAGIC.to_be_bytes());
        bytes.extend((slices.len() as u32).to_be_bytes());
        let mut offset = 8 + 20 * slices.len();
        for (cpu, slice) in slices {
            for value in [cpu.kind, cpu.subtype, offset as u32, slice.len() as u32, 0] {
                bytes.extend(value.to_be_bytes());
            }
            offset += slice.len();
        }
        for (_, slice) in slices {
            bytes.extend(slice);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Spec, build, library, normal, program, universal, weak};
    use super::*;

    #[test]
    fn a_thin_library_says_its_name_what_it_loads_and_where_it_looks() {
        let bytes = build(&Spec {
            rpaths: &["@loader_path/../lib", "/opt/x/lib"],
            min_macos: Some(0x000e_0500),
            ..library(
                "/opt/homebrew/opt/png/lib/libpng16.16.dylib",
                &[
                    normal("/opt/homebrew/opt/zlib/lib/libz.1.dylib"),
                    weak("@rpath/libmaybe.dylib"),
                    ("@loader_path/libre.dylib", LC_REEXPORT_DYLIB),
                    ("/usr/lib/libSystem.B.dylib", LC_LOAD_UPWARD_DYLIB),
                    ("@rpath/liblazy.dylib", LC_LAZY_LOAD_DYLIB),
                ],
            )
        });
        let file = read(&bytes).unwrap();
        assert!(!file.universal);
        let image = file.image(Cpu::ARM64).unwrap();
        assert_eq!(image.kind, FileKind::Library);
        assert_eq!(image.id.as_deref(), Some("/opt/homebrew/opt/png/lib/libpng16.16.dylib"));
        let loads: Vec<(&str, LoadKind)> =
            image.loads.iter().map(|load| (load.name.as_str(), load.kind)).collect();
        assert_eq!(
            loads,
            [
                ("/opt/homebrew/opt/zlib/lib/libz.1.dylib", LoadKind::Normal),
                ("@rpath/libmaybe.dylib", LoadKind::Weak),
                ("@loader_path/libre.dylib", LoadKind::Reexport),
                ("/usr/lib/libSystem.B.dylib", LoadKind::Upward),
                ("@rpath/liblazy.dylib", LoadKind::Lazy),
            ]
        );
        assert_eq!(image.rpaths, ["@loader_path/../lib", "/opt/x/lib"]);
        assert_eq!(image.min_macos.map(|version| version.to_string()).as_deref(), Some("14.5"));
        assert_eq!(MacosVersion(0x000f_0102).to_string(), "15.1.2");
        assert!(file.image(Cpu::X86_64).is_none());
    }

    #[test]
    fn a_universal_file_gives_the_slice_of_the_processor() {
        let arm = build(&library("@rpath/libu.dylib", &[normal("@rpath/libarm.dylib")]));
        let intel = build(&Spec {
            cpu: Some(Cpu::X86_64),
            ..library("@rpath/libu.dylib", &[normal("@rpath/libintel.dylib")])
        });
        let arm64e = build(&Spec {
            cpu: Some(Cpu { kind: CPU_TYPE_ARM64, subtype: 2 }),
            ..library("@rpath/libu.dylib", &[normal("@rpath/libarm64e.dylib")])
        });
        let i386 = vec![0xce, 0xfa, 0xed, 0xfe];
        let bytes = universal(&[
            (Cpu { kind: 7, subtype: 3 }, i386),
            (Cpu { kind: CPU_TYPE_ARM64, subtype: 2 }, arm64e),
            (Cpu::X86_64, intel),
            (Cpu::ARM64, arm),
        ]);
        let file = read(&bytes).unwrap();
        assert!(file.universal);
        assert_eq!(file.images.len(), 3, "the 32-bit slice is left out");
        let name = |cpu| file.image(cpu).unwrap().loads[0].name.clone();
        assert_eq!(name(Cpu::ARM64), "@rpath/libarm.dylib", "the exact subtype wins");
        assert_eq!(name(Cpu::X86_64), "@rpath/libintel.dylib");
        assert_eq!(name(Cpu { kind: CPU_TYPE_ARM64, subtype: 1 }), "@rpath/libarm64e.dylib");

        let mut wrong = bytes.clone();
        // The offset of the last slice, past the end.
        let at = 8 + 3 * 20 + 8;
        wrong[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(
            read(&wrong),
            Err(MachOError::Malformed("a slice lies beyond the end of the file"))
        );
    }

    #[test]
    fn what_is_no_mach_o_file_or_broken_is_said_so() {
        assert_eq!(read(b"#!/bin/sh\n"), Err(MachOError::NotMachO));
        assert_eq!(read(b"\x7fELF\x02\x01\x01"), Err(MachOError::NotMachO));
        assert_eq!(read(&[0xcf, 0xfa]), Err(MachOError::NotMachO));
        let thirty_two = read(&[0xce, 0xfa, 0xed, 0xfe, 7, 0, 0, 0]).unwrap();
        assert!(thirty_two.images.is_empty(), "macOS runs no 32-bit code");

        let bytes = build(&library("@rpath/liba.dylib", &[normal("/opt/b/libb.dylib")]));
        for length in [5, 31, 40, bytes.len() - 1] {
            assert!(matches!(read(&bytes[..length]), Err(MachOError::Malformed(_))), "{length}");
        }
        let with = |at: usize, value: u32| {
            let mut changed = bytes.clone();
            changed[at..at + 4].copy_from_slice(&value.to_le_bytes());
            read(&changed)
        };
        // The fields of the header and of the first command, LC_ID_DYLIB.
        assert_eq!(
            with(20, u32::MAX),
            Err(MachOError::Malformed("its load commands run past its end"))
        );
        assert_eq!(
            with(16, 1000),
            Err(MachOError::Malformed("it has more load commands than room for them"))
        );
        assert_eq!(
            with(36, 4),
            Err(MachOError::Malformed("a load command is shorter than its header"))
        );
        assert_eq!(
            with(36, 4096),
            Err(MachOError::Malformed("a load command runs past the load commands"))
        );
        assert_eq!(
            with(40, 8),
            Err(MachOError::Malformed("a name overlaps the fields of its load command"))
        );
        assert_eq!(
            with(40, 4000),
            Err(MachOError::Malformed("a name lies outside its load command"))
        );
        let mut unterminated = bytes.clone();
        let id_end = 32 + 48;
        unterminated[32 + 24..id_end].fill(b'x');
        assert_eq!(
            read(&unterminated),
            Err(MachOError::Malformed("a name is not terminated inside its load command"))
        );

        let mut fat = universal(&[(Cpu::ARM64, bytes.clone())]);
        fat[8 + 8..8 + 12].copy_from_slice(&u32::MAX.to_be_bytes());
        fat[8 + 12..8 + 16].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(
            read(&fat),
            Err(MachOError::Malformed("a slice lies beyond the end of the file"))
        );
        let mut wide = vec![0xca, 0xfe, 0xba, 0xbf, 0, 0, 0, 1];
        wide.extend(CPU_TYPE_ARM64.to_be_bytes());
        wide.extend(0u32.to_be_bytes());
        wide.extend(u64::MAX.to_be_bytes());
        wide.extend(2u64.to_be_bytes());
        assert_eq!(read(&wide), Err(MachOError::Malformed("an offset is too large")));
        let many = [0xca, 0xfe, 0xba, 0xbe, 0xff, 0xff, 0xff, 0xff];
        assert_eq!(read(&many), Err(MachOError::Malformed("it ends early")));
        let not_64 = universal(&[(Cpu::ARM64, vec![0xce, 0xfa, 0xed, 0xfe, 0, 0, 0, 0])]);
        assert_eq!(
            read(&not_64),
            Err(MachOError::Malformed("a slice for a 64-bit processor is no 64-bit file"))
        );
    }

    struct Machine(BTreeMap<PathBuf, Vec<u8>>);

    impl Files for Machine {
        fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
            self.0.get(path).cloned()
        }
    }

    fn machine(files: &[(&str, Vec<u8>)]) -> Machine {
        Machine(files.iter().map(|(path, bytes)| (PathBuf::from(path), bytes.clone())).collect())
    }

    fn start(path: &str, bytes: &[u8]) -> Start {
        Start { path: path.into(), file: read(bytes).unwrap() }
    }

    fn found(walk: &Walk) -> Vec<(&str, &str)> {
        walk.libraries
            .iter()
            .map(|library| (library.file_name.as_str(), library.path.to_str().unwrap()))
            .collect()
    }

    #[test]
    fn libraries_are_found_as_dyld_finds_them() {
        let mut machine = machine(&[
            (
                "/build/lib/libgeometry.1.dylib",
                build(&library(
                    "@rpath/libgeometry.1.dylib",
                    &[normal("@rpath/libcounter.0.2.dylib"), normal("/usr/lib/libc++.1.dylib")],
                )),
            ),
            (
                "/build/lib/libcounter.0.2.dylib",
                build(&library("@rpath/libcounter.0.2.dylib", &[])),
            ),
            ("/build/bin/../tools/libtool.dylib", build(&library("@rpath/libtool.dylib", &[]))),
            (
                "/opt/homebrew/opt/png/lib/libpng16.16.dylib",
                build(&library(
                    "/opt/homebrew/opt/png/lib/libpng16.16.dylib",
                    &[
                        normal("/opt/homebrew/opt/zlib/lib/libz.1.dylib"),
                        normal("@loader_path/../deep/libdeep.dylib"),
                        weak("@rpath/libmaybe.dylib"),
                    ],
                )),
            ),
            (
                "/opt/homebrew/opt/zlib/lib/libz.1.dylib",
                build(&library("/opt/homebrew/opt/zlib/lib/libz.1.dylib", &[])),
            ),
            (
                "/opt/homebrew/opt/png/lib/../deep/libdeep.dylib",
                build(&Spec {
                    rpaths: &["@loader_path/../conan"],
                    ..library("@rpath/libdeep.3.dylib", &[normal("@rpath/libconan.dylib")])
                }),
            ),
            (
                "/opt/homebrew/opt/png/lib/../deep/../conan/libconan.dylib",
                build(&library("@rpath/libconan.dylib", &[])),
            ),
            ("/conan/z/lib/libz.1.dylib", build(&library("@rpath/libz.1.dylib", &[]))),
            ("/conan/z/lib/libc++.1.dylib", build(&library("@rpath/libc++.1.dylib", &[]))),
        ]);
        let app = build(&program(
            &[
                normal("@rpath/libgeometry.1.dylib"),
                normal("/opt/homebrew/opt/png/lib/libpng16.16.dylib"),
                normal("/usr/lib/libSystem.B.dylib"),
                normal(
                    "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
                ),
                normal("@executable_path/../tools/libtool.dylib"),
            ],
            &["/build/lib", "@executable_path/../nowhere"],
        ));
        let starts = [start("/build/bin/app", &app)];
        let mut walk = Walk::new(Cpu::ARM64);
        walk.add(&starts, Path::new("/build/bin"), &[], &mut machine).unwrap();
        assert_eq!(
            found(&walk),
            [
                ("libgeometry.1.dylib", "/build/lib/libgeometry.1.dylib"),
                ("libpng16.16.dylib", "/opt/homebrew/opt/png/lib/libpng16.16.dylib"),
                ("libtool.dylib", "/build/bin/../tools/libtool.dylib"),
                ("libcounter.0.2.dylib", "/build/lib/libcounter.0.2.dylib"),
                ("libz.1.dylib", "/opt/homebrew/opt/zlib/lib/libz.1.dylib"),
                ("libdeep.3.dylib", "/opt/homebrew/opt/png/lib/../deep/libdeep.dylib"),
                ("libconan.dylib", "/opt/homebrew/opt/png/lib/../deep/../conan/libconan.dylib"),
            ]
        );
        let system: Vec<&str> = walk.system.iter().map(String::as_str).collect();
        assert_eq!(
            system,
            ["CoreFoundation.framework", "libSystem.B.dylib", "libc++.1.dylib"],
            "the system's are never read"
        );
        assert_eq!(walk.absent.iter().collect::<Vec<_>>(), ["libmaybe.dylib"], "loaded weakly");
        let loads: Vec<(&str, &str)> = walk
            .loads_of(Path::new("/opt/homebrew/opt/png/lib/libpng16.16.dylib"))
            .filter_map(|(name, target)| match target {
                Target::Library(library) => Some((name, library.file_name.as_str())),
                Target::Framework(_) => None,
            })
            .collect();
        assert_eq!(
            loads,
            [
                ("/opt/homebrew/opt/zlib/lib/libz.1.dylib", "libz.1.dylib"),
                ("@loader_path/../deep/libdeep.dylib", "libdeep.3.dylib"),
            ]
        );

        let mut walk = Walk::new(Cpu::ARM64);
        let library_path = [PathBuf::from("/conan/z/lib")];
        walk.add(&starts, Path::new("/build/bin"), &library_path, &mut machine).unwrap();
        let libz = walk.libraries.iter().find(|library| library.file_name == "libz.1.dylib");
        assert_eq!(
            libz.unwrap().path,
            Path::new("/conan/z/lib/libz.1.dylib"),
            "DYLD_LIBRARY_PATH comes first"
        );
        assert!(walk.system.contains("libc++.1.dylib"));

        let plugin = build(&Spec {
            kind: MH_BUNDLE,
            ..program(
                &[normal("@rpath/libcounter.0.2.dylib"), normal("@rpath/libnew.dylib")],
                &["@loader_path/../../lib"],
            )
        });
        machine.0.insert(
            "/qt/plugins/platforms/../../lib/libnew.dylib".into(),
            build(&library("@rpath/libnew.dylib", &[])),
        );
        machine.0.insert(
            "/qt/plugins/platforms/../../lib/libcounter.0.2.dylib".into(),
            build(&library("@rpath/libcounter.0.2.dylib", &[])),
        );
        let copied = [start("/qt/plugins/platforms/libqcocoa.dylib", &plugin)];
        walk.add(&copied, Path::new("/build/bin"), &[], &mut machine).unwrap();
        let added: Vec<&str> =
            walk.libraries[7..].iter().map(|library| library.path.to_str().unwrap()).collect();
        assert_eq!(
            added,
            [
                "/qt/plugins/platforms/../../lib/libcounter.0.2.dylib",
                "/qt/plugins/platforms/../../lib/libnew.dylib"
            ],
            "a file copied elsewhere brings what it loads"
        );
    }

    #[test]
    fn a_library_found_nowhere_or_a_framework_outside_the_system_is_an_error() {
        let mut machine = machine(&[(
            "/opt/qt/lib/QtCore.framework/Versions/A/QtCore",
            build(&library("/opt/qt/lib/QtCore.framework/Versions/A/QtCore", &[])),
        )]);
        let app = build(&program(&[normal("@rpath/libgone.dylib")], &["/build/lib", "/opt/lib"]));
        let mut walk = Walk::new(Cpu::ARM64);
        let error = walk
            .add(&[start("/build/bin/app", &app)], Path::new("/build/bin"), &[], &mut machine)
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "/build/bin/app loads @rpath/libgone.dylib, which is found nowhere\n  fracht looked \
             for /build/lib/libgone.dylib, /opt/lib/libgone.dylib; it is no library of macOS, so \
             the program starts neither here nor on another Mac without it: install it, or link \
             with it where it is"
        );
        let relative = build(&program(&[normal("libplain.dylib")], &[]));
        let error = walk
            .add(&[start("/build/bin/rel", &relative)], Path::new("/build/bin"), &[], &mut machine)
            .unwrap_err();
        assert!(error.to_string().contains("fracht follows absolute install names and those"));

        let odd = build(&program(&[normal("/opt/qt/lib/QtCore.framework/Headers/QtCore")], &[]));
        let error = walk
            .add(&[start("/build/bin/odd", &odd)], Path::new("/build/bin"), &[], &mut machine)
            .unwrap_err();
        assert_eq!(
            error,
            WalkError::Framework {
                by: "/build/bin/odd".into(),
                name: "/opt/qt/lib/QtCore.framework/Headers/QtCore".into()
            }
        );
        assert!(error.to_string().contains("which is no framework that fracht can bundle"));
    }

    #[test]
    fn a_library_for_another_processor_is_passed_over_and_a_universal_one_is_followed() {
        let intel = Spec { cpu: Some(Cpu::X86_64), ..library("@rpath/libz.1.dylib", &[]) };
        let both = universal(&[
            (
                Cpu::X86_64,
                build(&Spec { cpu: Some(Cpu::X86_64), ..library("@rpath/libu.dylib", &[]) }),
            ),
            (Cpu::ARM64, build(&library("@rpath/libu.dylib", &[normal("@rpath/libz.1.dylib")]))),
        ]);
        let mut machine = machine(&[
            ("/first/libz.1.dylib", build(&intel)),
            ("/first/libu.dylib", both),
            ("/second/libz.1.dylib", build(&library("@rpath/libz.1.dylib", &[]))),
            ("/text/libz.1.dylib", b"--- !tapi-tbd".to_vec()),
        ]);
        let app = build(&program(&[normal("@rpath/libu.dylib")], &["/text", "/first", "/second"]));
        let mut walk = Walk::new(Cpu::ARM64);
        walk.add(&[start("/b/app", &app)], Path::new("/b"), &[], &mut machine).unwrap();
        assert_eq!(
            found(&walk),
            [("libu.dylib", "/first/libu.dylib"), ("libz.1.dylib", "/second/libz.1.dylib")]
        );
        assert!(walk.files[0].universal);
        let mut walk = Walk::new(Cpu::X86_64);
        walk.add(&[start("/b/app", &app)], Path::new("/b"), &[], &mut machine).unwrap();
        assert!(walk.libraries.is_empty(), "the program has no code for Intel");

        machine.0.insert("/broken/libz.1.dylib".into(), b"\xcf\xfa\xed\xfe broken".to_vec());
        let app = build(&program(&[normal("@rpath/libz.1.dylib")], &["/broken", "/second"]));
        let error = Walk::new(Cpu::ARM64)
            .add(&[start("/b/app", &app)], Path::new("/b"), &[], &mut machine)
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "/b/app loads /broken/libz.1.dylib, but it is a Mach-O file that cannot be read: it ends early"
        );
    }

    #[test]
    fn a_framework_binary_is_split_from_the_path_that_loads_it() {
        let split = |path: &str| {
            framework_binary(path).map(|binary| (binary.dir, binary.name, binary.version))
        };
        let versioned =
            |dir: &str| Some((dir.to_owned(), "QtCore".to_owned(), Some("A".to_owned())));
        assert_eq!(
            split("/opt/qt/lib/QtCore.framework/Versions/A/QtCore"),
            versioned("/opt/qt/lib/QtCore.framework")
        );
        assert_eq!(
            split("@rpath/QtCore.framework/Versions/A/QtCore"),
            versioned("@rpath/QtCore.framework")
        );
        assert_eq!(
            split("@loader_path/../Frameworks/QtCore.framework/Versions/A/QtCore"),
            versioned("@loader_path/../Frameworks/QtCore.framework")
        );
        assert_eq!(
            split("@executable_path/../Frameworks/QtCore.framework/QtCore"),
            Some((
                "@executable_path/../Frameworks/QtCore.framework".to_owned(),
                "QtCore".to_owned(),
                None
            ))
        );
        assert_eq!(
            split("/x/Outer.framework/Frameworks/QtCore.framework/Versions/B/QtCore"),
            versioned("/x/Outer.framework/Frameworks/QtCore.framework").map(|(dir, name, _)| (
                dir,
                name,
                Some("B".to_owned())
            )),
            "the innermost framework is the one that is loaded"
        );
        for refused in [
            "/opt/lib/libz.dylib",
            "/x/QtCore.framework/Headers/QtCore",
            "/x/QtCore.framework/Versions/A/Other",
            "/x/QtCore.framework/Versions/A/Resources/QtCore",
            "/x/QtCore.framework/Versions/../QtCore",
            "/x/QtCore.framework/Versions//QtCore",
            "/x/QtCore.framework",
            "/x/.framework/Versions/A/",
            "/x/...framework/Versions/A/..",
        ] {
            assert_eq!(split(refused), None, "{refused}");
        }
    }

    /// `/opt/qt/lib/QtGui.framework` loads `QtCore` by `@rpath` and a plain
    /// library of its own; `QtCore` is also reached by its top-level link
    /// and by `Versions/Current`.
    struct Linked {
        files: Machine,
        links: BTreeMap<PathBuf, PathBuf>,
    }

    impl Files for Linked {
        fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
            self.files.read(path)
        }

        fn canonical(&mut self, path: &Path) -> Option<PathBuf> {
            Some(self.links.get(path).cloned().unwrap_or_else(|| path.to_owned()))
        }
    }

    fn qt_machine() -> Linked {
        let core = "/opt/qt/lib/QtCore.framework";
        let gui = "/opt/qt/lib/QtGui.framework";
        let id = |dir: &str, name: &str| format!("{dir}/Versions/A/{name}");
        let files = machine(&[
            (
                &id(core, "QtCore"),
                build(&library(&id(core, "QtCore"), &[normal("/usr/lib/libc++.1.dylib")])),
            ),
            (
                &id(gui, "QtGui"),
                build(&Spec {
                    rpaths: &["/opt/qt/lib"],
                    ..library(
                        &id(gui, "QtGui"),
                        &[
                            normal("@rpath/QtCore.framework/Versions/Current/QtCore"),
                            normal("/opt/png/lib/libpng.dylib"),
                        ],
                    )
                }),
            ),
            ("/opt/png/lib/libpng.dylib", build(&library("/opt/png/lib/libpng.dylib", &[]))),
        ]);
        let mut links = BTreeMap::new();
        for (link, real) in [
            (format!("{core}/Versions/Current/QtCore"), id(core, "QtCore")),
            (format!("{core}/QtCore"), id(core, "QtCore")),
            (format!("{gui}/QtGui"), id(gui, "QtGui")),
        ] {
            links.insert(PathBuf::from(link), PathBuf::from(real));
        }
        let mut machine = Linked { files, links };
        for (link, real) in machine.links.clone() {
            let bytes = machine.files.0.get(&real).cloned().unwrap_or_default();
            machine.files.0.insert(link, bytes);
        }
        machine
    }

    #[test]
    fn frameworks_are_found_through_their_links_once_and_their_dependencies_with_them() {
        let mut machine = qt_machine();
        let app = build(&program(
            &[
                normal("/opt/qt/lib/QtGui.framework/QtGui"),
                normal("/opt/qt/lib/QtCore.framework/QtCore"),
                normal("/System/Library/Frameworks/Cocoa.framework/Versions/A/Cocoa"),
                weak("@rpath/QtMaybe.framework/Versions/A/QtMaybe"),
            ],
            &[],
        ));
        let mut walk = Walk::new(Cpu::ARM64);
        walk.add(&[start("/b/bin/app", &app)], Path::new("/b/bin"), &[], &mut machine).unwrap();
        let frameworks: Vec<(&str, Option<&str>, &str)> = walk
            .frameworks
            .iter()
            .map(|framework| {
                (
                    framework.name.as_str(),
                    framework.version.as_deref(),
                    framework.dir.to_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            frameworks,
            [
                ("QtGui", Some("A"), "/opt/qt/lib/QtGui.framework"),
                ("QtCore", Some("A"), "/opt/qt/lib/QtCore.framework"),
            ],
            "QtCore is one framework however it is loaded"
        );
        assert_eq!(found(&walk), [("libpng.dylib", "/opt/png/lib/libpng.dylib")]);
        assert_eq!(walk.framework_files.len(), 2);
        assert!(walk.system.contains("Cocoa.framework"));
        assert!(walk.absent.contains("QtMaybe.framework"), "a weak framework found nowhere");

        let relinked = read(&app).unwrap();
        let gui = &walk.framework_files[0];
        let changes = walk.changes(&[Placed {
            place: "bin/app".into(),
            file: &relinked,
            walked: Path::new("/b/bin/app"),
        }]);
        let edits: Vec<(&str, &[Edit])> =
            changes.iter().map(|(place, change)| (place.as_str(), &change.edits[..])).collect();
        assert_eq!(
            edits,
            [
                (
                    "Frameworks/QtCore.framework/Versions/A/QtCore",
                    &[Edit::Id("@rpath/QtCore.framework/Versions/A/QtCore".into())][..]
                ),
                (
                    "Frameworks/QtGui.framework/Versions/A/QtGui",
                    &[
                        Edit::Id("@rpath/QtGui.framework/Versions/A/QtGui".into()),
                        Edit::Change {
                            from: "@rpath/QtCore.framework/Versions/Current/QtCore".into(),
                            to: "@loader_path/../../../QtCore.framework/Versions/A/QtCore".into()
                        },
                        Edit::Change {
                            from: "/opt/png/lib/libpng.dylib".into(),
                            to: "@loader_path/../../../../lib/libpng.dylib".into()
                        },
                        Edit::DeleteRunPath("/opt/qt/lib".into()),
                    ][..]
                ),
                (
                    "bin/app",
                    &[
                        Edit::Change {
                            from: "/opt/qt/lib/QtGui.framework/QtGui".into(),
                            to: "@loader_path/../Frameworks/QtGui.framework/Versions/A/QtGui"
                                .into()
                        },
                        Edit::Change {
                            from: "/opt/qt/lib/QtCore.framework/QtCore".into(),
                            to: "@loader_path/../Frameworks/QtCore.framework/Versions/A/QtCore"
                                .into()
                        },
                    ][..]
                ),
                ("lib/libpng.dylib", &[Edit::Id("@rpath/libpng.dylib".into())][..]),
            ]
        );
        assert!(gui.image(Cpu::ARM64).is_some());
    }

    #[test]
    fn a_framework_whose_link_leads_elsewhere_than_its_name_is_refused() {
        let mut machine = qt_machine();
        machine.links.insert(
            "/opt/qt/lib/QtCore.framework/QtCore".into(),
            "/opt/other/Other.framework/Versions/A/Other".into(),
        );
        let app = build(&program(&[normal("/opt/qt/lib/QtCore.framework/QtCore")], &[]));
        let error = Walk::new(Cpu::ARM64)
            .add(&[start("/b/bin/app", &app)], Path::new("/b/bin"), &[], &mut machine)
            .unwrap_err();
        assert!(matches!(error, WalkError::Framework { .. }), "{error}");

        let missing =
            build(&program(&[normal("/opt/qt/lib/QtNone.framework/Versions/A/QtNone")], &[]));
        let error = Walk::new(Cpu::ARM64)
            .add(&[start("/b/bin/app", &missing)], Path::new("/b/bin"), &[], &mut machine)
            .unwrap_err();
        assert!(matches!(error, WalkError::NotFound { .. }), "{error}");
    }

    #[test]
    fn a_framework_loads_its_neighbours_relative_to_where_it_is_in_the_bundle() {
        let framework = |name: &str, version: Option<&str>| FoundFramework {
            name: name.into(),
            version: version.map(Into::into),
            dir: PathBuf::new(),
            path: PathBuf::new(),
        };
        let core = framework("QtCore", Some("A"));
        assert_eq!(
            framework_load_name("bin/app", &core),
            "@loader_path/../Frameworks/QtCore.framework/Versions/A/QtCore"
        );
        assert_eq!(
            framework_load_name("lib/libx.dylib", &core),
            "@loader_path/../Frameworks/QtCore.framework/Versions/A/QtCore"
        );
        assert_eq!(
            framework_load_name("plugins/platforms/libqcocoa.dylib", &core),
            "@loader_path/../../Frameworks/QtCore.framework/Versions/A/QtCore"
        );
        assert_eq!(
            framework_load_name("Frameworks/QtGui.framework/Versions/A/QtGui", &core),
            "@loader_path/../../../QtCore.framework/Versions/A/QtCore"
        );
        assert_eq!(
            framework_load_name("Frameworks/QtGui.framework/QtGui", &framework("QtCore", None)),
            "@loader_path/../QtCore.framework/QtCore"
        );
        assert_eq!(
            framework_load_name("start", &core),
            "@loader_path/Frameworks/QtCore.framework/Versions/A/QtCore"
        );
    }

    #[test]
    fn names_of_libraries_and_of_frameworks() {
        assert!(is_system("/usr/lib/libSystem.B.dylib") && is_system("/System/Library/x"));
        assert!(!is_system("/usr/local/lib/libz.dylib") && !is_system("/usr/libx/y"));
        assert!(is_framework("/opt/qt/lib/QtCore.framework/Versions/A/QtCore"));
        assert!(!is_framework("/opt/lib/.framework/x") && !is_framework("/opt/libframework.dylib"));
        assert_eq!(
            shown("/System/Library/Frameworks/Cocoa.framework/Versions/A/Cocoa"),
            "Cocoa.framework"
        );
        assert_eq!(shown("@rpath/libz.1.dylib"), "libz.1.dylib");
        assert_eq!(shown("odd/"), "odd/");
        assert_eq!(Cpu::of(Arch::Aarch64), Some(Cpu::ARM64));
        assert_eq!(Cpu::of(Arch::X86), None);
        assert_eq!(
            expanded("@loader_path/../lib", Path::new("/b/lib"), Path::new("/b/bin")),
            Some("/b/lib/../lib".into())
        );
        assert_eq!(
            expanded("@executable_path", Path::new("/l"), Path::new("/b/bin")),
            Some("/b/bin".into())
        );
        assert_eq!(expanded("@loader_pathx", Path::new("/l"), Path::new("/e")), None);
        assert_eq!(expanded("lib", Path::new("/l"), Path::new("/e")), None);
    }

    #[test]
    fn each_file_of_the_bundle_gets_what_makes_it_load_from_the_bundle() {
        let png = build(&Spec {
            rpaths: &["/opt/png/lib"],
            min_macos: Some(0x000f_0000),
            ..library("/opt/png/lib/libpng16.16.dylib", &[normal("/opt/z/libz.1.dylib")])
        });
        let mut machine = machine(&[
            ("/opt/png/lib/libpng16.16.dylib", png),
            ("/opt/z/libz.1.dylib", build(&library("@rpath/libz.1.dylib", &[]))),
        ]);
        let app = build(&Spec {
            min_macos: Some(0x000e_0000),
            ..program(&[normal("/opt/png/lib/libpng16.16.dylib")], &["/opt/png/lib"])
        });
        let plugin = build(&program(&[normal("/opt/z/libz.1.dylib")], &[]));
        let starts = [start("/b/bin/app", &app)];
        let copied = start("/q/plugins/libp.dylib", &plugin);
        let mut walk = Walk::new(Cpu::ARM64);
        walk.add(&starts, Path::new("/b/bin"), &[], &mut machine).unwrap();
        walk.add(std::slice::from_ref(&copied), Path::new("/b/bin"), &[], &mut machine).unwrap();
        let relinked = read(&build(&program(
            &[normal("/opt/png/lib/libpng16.16.dylib")],
            &["@executable_path/../lib"],
        )))
        .unwrap();
        let changes = walk.changes(&[
            Placed { place: "bin/app".into(), file: &relinked, walked: Path::new("/b/bin/app") },
            Placed { place: "plugins/libp.dylib".into(), file: &copied.file, walked: &copied.path },
        ]);
        let edits: Vec<(&str, &[Edit])> =
            changes.iter().map(|(place, change)| (place.as_str(), &change.edits[..])).collect();
        assert_eq!(
            edits,
            [
                (
                    "bin/app",
                    &[Edit::Change {
                        from: "/opt/png/lib/libpng16.16.dylib".into(),
                        to: "@loader_path/../lib/libpng16.16.dylib".into()
                    }][..]
                ),
                (
                    "lib/libpng16.16.dylib",
                    &[
                        Edit::Id("@rpath/libpng16.16.dylib".into()),
                        Edit::Change {
                            from: "/opt/z/libz.1.dylib".into(),
                            to: "@loader_path/libz.1.dylib".into()
                        },
                        Edit::DeleteRunPath("/opt/png/lib".into()),
                    ][..]
                ),
                ("lib/libz.1.dylib", &[][..]),
                (
                    "plugins/libp.dylib",
                    &[Edit::Change {
                        from: "/opt/z/libz.1.dylib".into(),
                        to: "@loader_path/../lib/libz.1.dylib".into()
                    }][..]
                ),
            ]
        );
        let newest = changes.values().filter_map(|change| change.min_macos).max();
        assert_eq!(newest, Some(MacosVersion(0x000f_0000)), "a library may need a newer macOS");
    }

    #[test]
    fn copies_load_their_libraries_relative_to_themselves_and_look_nowhere_else() {
        assert_eq!(load_name("bin/app", "libz.1.dylib"), "@loader_path/../lib/libz.1.dylib");
        assert_eq!(load_name("lib/libpng16.16.dylib", "libz.1.dylib"), "@loader_path/libz.1.dylib");
        assert_eq!(
            load_name("plugins/platforms/libqcocoa.dylib", "libQtGui.dylib"),
            "@loader_path/../../lib/libQtGui.dylib"
        );
        assert_eq!(load_name("helper", "libz.dylib"), "@loader_path/lib/libz.dylib");

        let png = read(&build(&Spec {
            rpaths: &["/opt/homebrew/lib", "@loader_path", "/opt/homebrew/lib"],
            ..library(
                "/opt/homebrew/opt/png/lib/libpng16.16.dylib",
                &[normal("/opt/z/libz.1.dylib")],
            )
        }))
        .unwrap();
        let changes = [
            ("/opt/z/libz.1.dylib".to_owned(), "@loader_path/libz.1.dylib".to_owned()),
            ("/opt/z/libz.1.dylib".to_owned(), "@loader_path/libz.1.dylib".to_owned()),
            ("@loader_path/same.dylib".to_owned(), "@loader_path/same.dylib".to_owned()),
        ];
        let png_edits = edits(&png, Some("@rpath/libpng16.16.dylib"), &changes);
        assert_eq!(
            png_edits,
            [
                Edit::Id("@rpath/libpng16.16.dylib".into()),
                Edit::Change {
                    from: "/opt/z/libz.1.dylib".into(),
                    to: "@loader_path/libz.1.dylib".into()
                },
                Edit::DeleteRunPath("/opt/homebrew/lib".into()),
            ]
        );
        let invocation = install_name_tool(
            Path::new("/usr/bin/install_name_tool"),
            Path::new("/b/lib/libpng16.16.dylib"),
            &png_edits,
        );
        assert_eq!(
            invocation.args.join(" "),
            "-id @rpath/libpng16.16.dylib -change /opt/z/libz.1.dylib @loader_path/libz.1.dylib \
             -delete_rpath /opt/homebrew/lib /b/lib/libpng16.16.dylib"
        );
        assert_eq!(
            codesign(Path::new("/usr/bin/codesign"), Path::new("/b/bin/app")).args,
            ["--force", "--sign", "-", "/b/bin/app"]
        );

        let done = read(&build(&library("@rpath/libz.1.dylib", &[]))).unwrap();
        assert!(edits(&done, Some("@rpath/libz.1.dylib"), &[]).is_empty());
        let app = read(&build(&program(&[], &["/build/lib"]))).unwrap();
        assert_eq!(
            edits(&app, Some("@rpath/app"), &[]),
            [Edit::DeleteRunPath("/build/lib".into())],
            "a program has no install name"
        );

        let slice = |rpaths: &'static [&'static str], cpu| {
            build(&Spec { cpu: Some(cpu), rpaths, ..library("@rpath/libu.dylib", &[]) })
        };
        let both = read(&universal(&[
            (Cpu::ARM64, slice(&["/both", "/arm"], Cpu::ARM64)),
            (Cpu::X86_64, slice(&["/both"], Cpu::X86_64)),
        ]))
        .unwrap();
        assert_eq!(
            edits(&both, Some("@rpath/libu.dylib"), &[]),
            [Edit::DeleteRunPath("/both".into())]
        );
    }
}
