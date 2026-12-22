//! The dynamic section of ELF files, read from their bytes, and the walk
//! from a program to the shared libraries it loads. Nothing here asks
//! `readelf`, `ldd` or the loader, which old systems and containers may lack.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"\x7fELF";
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_SONAME: u64 = 14;
const DT_RPATH: u64 = 15;
const DT_RUNPATH: u64 = 29;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Elf32,
    Elf64,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ElfError {
    #[error("it is not an ELF file")]
    NotElf,
    #[error("it is an ELF file that cannot be read: {0}")]
    Malformed(&'static str),
}

/// What an ELF file says about loading it: its kind of processor and the
/// entries of its dynamic section that name libraries and where to find them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dynamic {
    pub class: Class,
    pub big_endian: bool,
    /// `e_machine`: 62 for x86_64, 3 for i386, 183 for AArch64.
    pub machine: u16,
    pub needed: Vec<String>,
    pub soname: Option<String>,
    pub rpath: Vec<String>,
    pub runpath: Vec<String>,
}

impl Dynamic {
    /// Whether a library of this kind can be loaded into a program of `other`'s.
    pub fn fits(&self, other: &Dynamic) -> bool {
        self.class == other.class
            && self.big_endian == other.big_endian
            && self.machine == other.machine
    }

    /// The directories the file names for its own libraries: `DT_RUNPATH`,
    /// or `DT_RPATH` if it has none, as the loader takes them.
    pub fn run_path(&self) -> &[String] {
        if self.runpath.is_empty() { &self.rpath } else { &self.runpath }
    }
}

pub fn is_elf(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

struct Reader<'a> {
    bytes: &'a [u8],
    big_endian: bool,
    class: Class,
}

impl Reader<'_> {
    fn u16(&self, at: u64) -> Result<u16, ElfError> {
        let field: [u8; 2] = self.field(at)?;
        Ok(if self.big_endian { u16::from_be_bytes(field) } else { u16::from_le_bytes(field) })
    }

    fn u32(&self, at: u64) -> Result<u32, ElfError> {
        let field: [u8; 4] = self.field(at)?;
        Ok(if self.big_endian { u32::from_be_bytes(field) } else { u32::from_le_bytes(field) })
    }

    fn u64(&self, at: u64) -> Result<u64, ElfError> {
        let field: [u8; 8] = self.field(at)?;
        Ok(if self.big_endian { u64::from_be_bytes(field) } else { u64::from_le_bytes(field) })
    }

    /// A word of the file's class: 4 bytes in a 32-bit file, 8 in a 64-bit one.
    fn word(&self, at: u64) -> Result<u64, ElfError> {
        match self.class {
            Class::Elf32 => self.u32(at).map(u64::from),
            Class::Elf64 => self.u64(at),
        }
    }

    fn word_size(&self) -> u64 {
        match self.class {
            Class::Elf32 => 4,
            Class::Elf64 => 8,
        }
    }

    fn field<const N: usize>(&self, at: u64) -> Result<[u8; N], ElfError> {
        let start =
            usize::try_from(at).map_err(|_| ElfError::Malformed("an offset is too large"))?;
        let slice = start
            .checked_add(N)
            .and_then(|end| self.bytes.get(start..end))
            .ok_or(ElfError::Malformed("it ends early"))?;
        let mut field = [0; N];
        field.copy_from_slice(slice);
        Ok(field)
    }
}

/// `base + offset`, refused where a crafted file would make it overflow.
fn offset(base: u64, offset: u64) -> Result<u64, ElfError> {
    base.checked_add(offset).ok_or(ElfError::Malformed("an offset is too large"))
}

struct Segment {
    kind: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
}

/// Reads the dynamic section of an ELF file. A file without one, such as a
/// static program, has no needed libraries.
pub fn read(bytes: &[u8]) -> Result<Dynamic, ElfError> {
    if !is_elf(bytes) {
        return Err(ElfError::NotElf);
    }
    let class = match bytes.get(4) {
        Some(1) => Class::Elf32,
        Some(2) => Class::Elf64,
        _ => return Err(ElfError::Malformed("its class is neither 32 nor 64 bits")),
    };
    let big_endian = match bytes.get(5) {
        Some(1) => false,
        Some(2) => true,
        _ => return Err(ElfError::Malformed("its byte order is unknown")),
    };
    let reader = Reader { bytes, big_endian, class };
    let machine = reader.u16(18)?;
    let (phoff, phentsize, phnum) = match class {
        Class::Elf32 => (u64::from(reader.u32(28)?), reader.u16(42)?, reader.u16(44)?),
        Class::Elf64 => (reader.u64(32)?, reader.u16(54)?, reader.u16(56)?),
    };
    let mut segments = Vec::new();
    for index in 0..u64::from(phnum) {
        let at = index
            .checked_mul(u64::from(phentsize))
            .and_then(|offset| offset.checked_add(phoff))
            .ok_or(ElfError::Malformed("its program headers lie beyond any file"))?;
        let kind = reader.u32(at)?;
        let segment = match class {
            Class::Elf32 => Segment {
                kind,
                offset: u64::from(reader.u32(offset(at, 4)?)?),
                vaddr: u64::from(reader.u32(offset(at, 8)?)?),
                filesz: u64::from(reader.u32(offset(at, 16)?)?),
            },
            Class::Elf64 => Segment {
                kind,
                offset: reader.u64(offset(at, 8)?)?,
                vaddr: reader.u64(offset(at, 16)?)?,
                filesz: reader.u64(offset(at, 32)?)?,
            },
        };
        segments.push(segment);
    }
    let mut dynamic = Dynamic {
        class,
        big_endian,
        machine,
        needed: Vec::new(),
        soname: None,
        rpath: Vec::new(),
        runpath: Vec::new(),
    };
    let Some(section) = segments.iter().find(|segment| segment.kind == PT_DYNAMIC) else {
        return Ok(dynamic);
    };

    let entry_size = 2 * reader.word_size();
    let mut entries = Vec::new();
    let (mut strtab, mut strsz) = (None, None);
    for index in 0..section.filesz / entry_size {
        let at = offset(section.offset, index * entry_size)?;
        let tag = reader.word(at)?;
        let value = reader.word(offset(at, reader.word_size())?)?;
        match tag {
            DT_NULL => break,
            DT_STRTAB => strtab = Some(value),
            DT_STRSZ => strsz = Some(value),
            DT_NEEDED | DT_SONAME | DT_RPATH | DT_RUNPATH => entries.push((tag, value)),
            _ => {}
        }
    }
    if entries.is_empty() {
        return Ok(dynamic);
    }
    let strtab = strtab.ok_or(ElfError::Malformed("its dynamic section has no string table"))?;
    let load = segments.iter().find(|segment| {
        segment.kind == PT_LOAD
            && segment.vaddr <= strtab
            && strtab - segment.vaddr < segment.filesz
    });
    let load = load.ok_or(ElfError::Malformed("its string table is in no loaded segment"))?;
    let start = offset(load.offset, strtab - load.vaddr)?;
    let end = match strsz {
        Some(size) => start.saturating_add(size),
        None => load.offset.saturating_add(load.filesz),
    };
    let start =
        usize::try_from(start).map_err(|_| ElfError::Malformed("an offset is too large"))?;
    let end = usize::try_from(end).unwrap_or(usize::MAX).min(bytes.len());
    let table = bytes.get(start..end).ok_or(ElfError::Malformed("it ends early"))?;
    let string = |offset: u64| -> Result<String, ElfError> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|offset| table.get(offset..))
            .ok_or(ElfError::Malformed("a name lies outside its string table"))?;
        let length = rest
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(ElfError::Malformed("a name is not terminated"))?;
        Ok(String::from_utf8_lossy(&rest[..length]).into_owned())
    };
    let split = |list: String| -> Vec<String> {
        list.split(':').filter(|dir| !dir.is_empty()).map(str::to_owned).collect()
    };
    for (tag, offset) in entries {
        let text = string(offset)?;
        match tag {
            DT_NEEDED => dynamic.needed.push(text),
            DT_SONAME => dynamic.soname = Some(text),
            DT_RPATH => dynamic.rpath.extend(split(text)),
            _ => dynamic.runpath.extend(split(text)),
        }
    }
    Ok(dynamic)
}

/// A file the walk starts from, such as a program.
#[derive(Clone, Debug)]
pub struct Start {
    pub path: PathBuf,
    pub dynamic: Dynamic,
}

/// A shared library the walk found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Its name in the bundle: its `DT_SONAME`, or the needed name if it has none.
    pub file_name: String,
    pub path: PathBuf,
}

/// The shared libraries that files load, found where fracht linked them
/// from, and the names it left to the system.
#[derive(Clone, Debug, Default)]
pub struct Walk {
    /// In the order they were found.
    pub libraries: Vec<Found>,
    /// What each start and each found library needs among `libraries`, by path.
    needs: BTreeMap<PathBuf, Vec<usize>>,
    /// Needed names that are left to the system, sorted.
    pub system: BTreeSet<String>,
}

/// What reads the files the walk looks at: `None` for a file that is not there.
pub trait Files {
    fn read(&mut self, path: &Path) -> Option<Vec<u8>>;
}

/// The libraries of glibc and musl and their loaders, which belong to the
/// system the program runs on even if a directory searched has a copy.
fn is_c_library(name: &str) -> bool {
    const PREFIXES: [&str; 20] = [
        "ld-linux",
        "ld64.so",
        "ld.so",
        "ld-musl-",
        "libc.so",
        "libc.musl-",
        "libm.so",
        "libpthread.so",
        "libdl.so",
        "librt.so",
        "libresolv.so",
        "libutil.so",
        "libmvec.so",
        "libanl.so",
        "libnsl.so",
        "libBrokenLocale.so",
        "libthread_db.so",
        "libnss_",
        "libc_malloc_debug.so",
        "libmemusage.so",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// Whether a name from a file can be the name of a file in a directory of
/// the bundle: one normal component, so that it cannot lead elsewhere.
pub fn is_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// A directory of a run path with `$ORIGIN` replaced by the directory of
/// the file that names it. Other tokens, such as `$LIB`, and relative
/// directories, which the loader takes from the current directory, are
/// not followed.
fn expanded(dir: &str, origin: &Path) -> Option<PathBuf> {
    let origin = origin.to_string_lossy();
    let dir = dir.replace("${ORIGIN}", &origin).replace("$ORIGIN", &origin);
    (dir.starts_with('/') && !dir.contains('$')).then(|| PathBuf::from(dir))
}

impl Walk {
    /// Follows what `starts` need: a name is looked for in `dirs`, then in
    /// the run path of the file that needs it, skipping `system_dirs`. A
    /// library found is followed in turn; a name not found is the system's.
    /// Libraries found by an earlier call are not looked for again.
    pub fn add(
        &mut self,
        starts: &[Start],
        dirs: &[PathBuf],
        is_system_dir: &dyn Fn(&Path) -> bool,
        files: &mut dyn Files,
    ) {
        let mut queue: VecDeque<(PathBuf, Dynamic)> =
            starts.iter().map(|start| (start.path.clone(), start.dynamic.clone())).collect();
        while let Some((path, dynamic)) = queue.pop_front() {
            if self.needs.contains_key(&path) {
                continue;
            }
            let origin = path.parent().map(Path::to_owned).unwrap_or_default();
            let own = dynamic.run_path().iter().filter_map(|dir| expanded(dir, &origin));
            let own: Vec<PathBuf> = own.filter(|dir| !is_system_dir(dir)).collect();
            let mut needs = Vec::new();
            for name in &dynamic.needed {
                if let Some(index) = self.known(name) {
                    needs.push(index);
                    continue;
                }
                if !is_file_name(name) || is_c_library(name) {
                    self.system.insert(name.clone());
                    continue;
                }
                let found = dirs.iter().chain(&own).find_map(|dir| {
                    let candidate = dir.join(name);
                    let library = read(&files.read(&candidate)?).ok()?;
                    library.fits(&dynamic).then_some((candidate, library))
                });
                let Some((found, library)) = found else {
                    self.system.insert(name.clone());
                    continue;
                };
                // A SONAME that is no plain file name would place the library elsewhere.
                let soname = library.soname.clone().filter(|soname| is_file_name(soname));
                let file_name = soname.unwrap_or_else(|| name.clone());
                if let Some(index) = self.known(&file_name) {
                    needs.push(index);
                    continue;
                }
                self.libraries.push(Found { file_name, path: found.clone() });
                needs.push(self.libraries.len() - 1);
                queue.push_back((found, library));
            }
            self.needs.insert(path, needs);
        }
        let found: BTreeSet<&str> =
            self.libraries.iter().map(|library| library.file_name.as_str()).collect();
        self.system.retain(|name| !found.contains(name.as_str()));
    }

    fn known(&self, name: &str) -> Option<usize> {
        self.libraries.iter().position(|library| library.file_name == name)
    }

    /// The libraries that the file at `path` loads, directly or through
    /// others, in the order the walk found them.
    pub fn reached_from(&self, path: &Path) -> Vec<&Found> {
        let mut reached = BTreeSet::new();
        let mut queue: VecDeque<usize> =
            self.needs.get(path).into_iter().flatten().copied().collect();
        while let Some(index) = queue.pop_front() {
            if !reached.insert(index) {
                continue;
            }
            let Some(library) = self.libraries.get(index) else { continue };
            queue.extend(self.needs.get(&library.path).into_iter().flatten().copied());
        }
        reached.into_iter().filter_map(|index| self.libraries.get(index)).collect()
    }
}

/// Builds small ELF files for tests: a dynamic section with the given
/// entries and nothing else.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) struct Spec<'a> {
        pub class: Class,
        pub big_endian: bool,
        pub machine: u16,
        pub needed: &'a [&'a str],
        pub soname: Option<&'a str>,
        pub rpath: Option<&'a str>,
        pub runpath: Option<&'a str>,
    }

    pub(crate) fn x86_64<'a>(needed: &'a [&'a str], soname: Option<&'a str>) -> Spec<'a> {
        Spec {
            class: Class::Elf64,
            big_endian: false,
            machine: 62,
            needed,
            soname,
            rpath: None,
            runpath: None,
        }
    }

    /// The string table sits at virtual address 0x1000 + its offset, so
    /// that only a reader that maps addresses to offsets finds it.
    pub(crate) fn build(spec: &Spec<'_>) -> Vec<u8> {
        let wide = spec.class == Class::Elf64;
        let word = if wide { 8 } else { 4 };
        let put = |bytes: &mut Vec<u8>, value: u64, size: usize| {
            let all = if spec.big_endian { value.to_be_bytes() } else { value.to_le_bytes() };
            if spec.big_endian {
                bytes.extend(&all[8 - size..]);
            } else {
                bytes.extend(&all[..size]);
            }
        };
        let mut strings = vec![0u8];
        let mut entries = Vec::new();
        let mut add = |tag: u64, text: &str| {
            entries.push((tag, strings.len() as u64));
            strings.extend(text.as_bytes());
            strings.push(0);
        };
        for name in spec.needed {
            add(DT_NEEDED, name);
        }
        if let Some(soname) = spec.soname {
            add(DT_SONAME, soname);
        }
        if let Some(rpath) = spec.rpath {
            add(DT_RPATH, rpath);
        }
        if let Some(runpath) = spec.runpath {
            add(DT_RUNPATH, runpath);
        }
        let header_size = if wide { 64 } else { 52 };
        let phentsize = if wide { 56 } else { 32 };
        let dynamic_offset = header_size + 2 * phentsize;
        let dynamic_size = (entries.len() + 3) * 2 * word;
        let strings_offset = dynamic_offset + dynamic_size;
        let total = strings_offset + strings.len();
        let base = 0x1000u64;

        let mut bytes = vec![0x7f, b'E', b'L', b'F', if wide { 2 } else { 1 }];
        bytes.push(if spec.big_endian { 2 } else { 1 });
        bytes.push(1);
        bytes.resize(16, 0);
        put(&mut bytes, 3, 2);
        put(&mut bytes, u64::from(spec.machine), 2);
        put(&mut bytes, 1, 4);
        put(&mut bytes, 0, word);
        put(&mut bytes, header_size as u64, word);
        put(&mut bytes, 0, word);
        put(&mut bytes, 0, 4);
        put(&mut bytes, header_size as u64, 2);
        put(&mut bytes, phentsize as u64, 2);
        put(&mut bytes, 2, 2);
        put(&mut bytes, 0, 2);
        put(&mut bytes, 0, 2);
        put(&mut bytes, 0, 2);
        assert_eq!(bytes.len(), header_size);
        let segment = |bytes: &mut Vec<u8>, kind: u64, offset: u64, size: u64| {
            put(bytes, kind, 4);
            if wide {
                put(bytes, 4, 4);
                put(bytes, offset, 8);
                put(bytes, base + offset, 8);
                put(bytes, base + offset, 8);
                put(bytes, size, 8);
                put(bytes, size, 8);
                put(bytes, 8, 8);
            } else {
                put(bytes, offset, 4);
                put(bytes, base + offset, 4);
                put(bytes, base + offset, 4);
                put(bytes, size, 4);
                put(bytes, size, 4);
                put(bytes, 4, 4);
                put(bytes, 4, 4);
            }
        };
        segment(&mut bytes, u64::from(PT_LOAD), 0, total as u64);
        segment(&mut bytes, u64::from(PT_DYNAMIC), dynamic_offset as u64, dynamic_size as u64);
        let strtab = base + strings_offset as u64;
        for (tag, value) in
            [(DT_STRTAB, strtab), (DT_STRSZ, strings.len() as u64)].into_iter().chain(entries)
        {
            put(&mut bytes, tag, word);
            put(&mut bytes, value, word);
        }
        put(&mut bytes, DT_NULL, word);
        put(&mut bytes, 0, word);
        assert_eq!(bytes.len(), strings_offset);
        bytes.extend(strings);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Spec, build, x86_64};
    use super::*;

    #[test]
    fn every_class_and_byte_order_is_read() {
        for (class, big_endian, machine) in [
            (Class::Elf64, false, 62),
            (Class::Elf32, false, 3),
            (Class::Elf64, true, 43),
            (Class::Elf32, true, 20),
        ] {
            let bytes = build(&Spec {
                class,
                big_endian,
                machine,
                needed: &["libB.so.1", "libc.so.6"],
                soname: Some("libA.so.2"),
                rpath: Some("/old"),
                runpath: Some("$ORIGIN:/opt/x/lib"),
            });
            let dynamic = read(&bytes).unwrap();
            assert_eq!(dynamic.class, class);
            assert_eq!(dynamic.big_endian, big_endian);
            assert_eq!(dynamic.machine, machine);
            assert_eq!(dynamic.needed, ["libB.so.1", "libc.so.6"]);
            assert_eq!(dynamic.soname.as_deref(), Some("libA.so.2"));
            assert_eq!(dynamic.rpath, ["/old"]);
            assert_eq!(dynamic.runpath, ["$ORIGIN", "/opt/x/lib"]);
            assert_eq!(dynamic.run_path(), ["$ORIGIN", "/opt/x/lib"], "RUNPATH hides RPATH");
        }
    }

    #[test]
    fn what_is_no_elf_file_or_broken_is_said_so() {
        assert_eq!(read(b"#!/bin/sh\n"), Err(ElfError::NotElf));
        assert_eq!(read(&[0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]), Err(ElfError::NotElf));
        let bytes = build(&x86_64(&["libz.so.1"], None));
        for length in [5, 20, 70, bytes.len() - 3] {
            assert!(matches!(read(&bytes[..length]), Err(ElfError::Malformed(_))), "{length}");
        }
        let mut odd = bytes.clone();
        odd[4] = 3;
        assert!(matches!(read(&odd), Err(ElfError::Malformed(_))));
    }

    #[test]
    fn offsets_that_would_overflow_are_an_error() {
        let mut bytes = build(&x86_64(&["libz.so.1"], None));
        // The offset of the first program header, PT_LOAD.
        bytes[64 + 8..64 + 16].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(read(&bytes), Err(ElfError::Malformed("an offset is too large")));
        let mut bytes = build(&x86_64(&["libz.so.1"], None));
        bytes[64 + 56 + 8..64 + 56 + 16].copy_from_slice(&(u64::MAX - 3).to_le_bytes());
        assert!(matches!(read(&bytes), Err(ElfError::Malformed(_))));
    }

    #[test]
    fn a_soname_that_is_no_plain_file_name_gives_way_to_the_needed_name() {
        for soname in ["../../../escaped-by-soname", "/etc/passwd", "..", "", "a/b"] {
            let mut machine = Machine(
                [(PathBuf::from("/deps/libfoo.so"), library(&[], soname, None))]
                    .into_iter()
                    .collect(),
            );
            let mut walk = Walk::default();
            let dirs = [PathBuf::from("/deps")];
            walk.add(&[start("/bin/app", &["libfoo.so"])], &dirs, &|_| false, &mut machine);
            assert_eq!(walk.libraries[0].file_name, "libfoo.so", "{soname}");
        }
        let mut machine = Machine(BTreeMap::new());
        let mut walk = Walk::default();
        walk.add(
            &[start("/bin/app", &["..", "../x.so"])],
            &[PathBuf::from("/d")],
            &|_| false,
            &mut machine,
        );
        assert!(walk.libraries.is_empty());
        assert!(is_file_name("libQt6Core.so.6") && !is_file_name("."));
    }

    #[test]
    fn a_file_without_a_dynamic_section_needs_nothing() {
        let mut bytes = build(&x86_64(&["libz.so.1"], None));
        // The second program header becomes PT_NULL.
        bytes[64 + 56] = 0;
        let dynamic = read(&bytes).unwrap();
        assert!(dynamic.needed.is_empty() && dynamic.soname.is_none());
    }

    struct Machine(BTreeMap<PathBuf, Vec<u8>>);

    impl Files for Machine {
        fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
            self.0.get(path).cloned()
        }
    }

    fn library(needed: &[&str], soname: &str, runpath: Option<&str>) -> Vec<u8> {
        build(&Spec { runpath, ..x86_64(needed, Some(soname)) })
    }

    fn start(path: &str, needed: &[&str]) -> Start {
        Start { path: path.into(), dynamic: read(&build(&x86_64(needed, None))).unwrap() }
    }

    #[test]
    fn libraries_are_followed_through_the_linked_directories_and_their_own_run_paths() {
        let mut machine = Machine(
            [
                ("/conan/a/lib/libA.so.1", library(&["libB.so.2", "libc.so.6"], "libA.so.1", None)),
                (
                    "/conan/b/lib/libB.so.2",
                    library(
                        &["libC.so.3", "libstdc++.so.6"],
                        "libB.so.2",
                        Some("$ORIGIN/../c:/usr/lib"),
                    ),
                ),
                ("/conan/b/lib/../c/libC.so.3", library(&["libm.so.6"], "libC.so.3", None)),
                ("/conan/a/lib/libc.so.6", library(&[], "libc.so.6", None)),
                ("/usr/lib/libstdc++.so.6", library(&[], "libstdc++.so.6", None)),
                ("/conan/a/lib/libz.so", library(&[], "libz.so.1", None)),
                ("/conan/a/lib/libz.so.1", library(&[], "libz.so.1", None)),
            ]
            .into_iter()
            .map(|(path, bytes)| (PathBuf::from(path), bytes))
            .collect(),
        );
        let dirs = [PathBuf::from("/conan/a/lib"), PathBuf::from("/conan/b/lib")];
        let is_system = |dir: &Path| dir == Path::new("/usr/lib");
        let mut walk = Walk::default();
        let program = start("/app/build/dev/bin/app", &["libA.so.1", "libz.so.1", "libgcc_s.so.1"]);
        let other = start("/app/build/dev/bin/tool", &["libz.so.1"]);
        walk.add(&[program, other], &dirs, &is_system, &mut machine);

        let found: Vec<(&str, &str)> = walk
            .libraries
            .iter()
            .map(|found| (found.file_name.as_str(), found.path.to_str().unwrap()))
            .collect();
        assert_eq!(
            found,
            [
                ("libA.so.1", "/conan/a/lib/libA.so.1"),
                ("libz.so.1", "/conan/a/lib/libz.so.1"),
                ("libB.so.2", "/conan/b/lib/libB.so.2"),
                ("libC.so.3", "/conan/b/lib/../c/libC.so.3"),
            ]
        );
        let system: Vec<&str> = walk.system.iter().map(String::as_str).collect();
        assert_eq!(
            system,
            ["libc.so.6", "libgcc_s.so.1", "libm.so.6", "libstdc++.so.6"],
            "glibc is the system's even where a copy is found, and system directories are not searched"
        );
        let reached = |path: &str| -> Vec<&str> {
            walk.reached_from(Path::new(path)).iter().map(|f| f.file_name.as_str()).collect()
        };
        assert_eq!(
            reached("/app/build/dev/bin/app"),
            ["libA.so.1", "libz.so.1", "libB.so.2", "libC.so.3"]
        );
        assert_eq!(reached("/app/build/dev/bin/tool"), ["libz.so.1"]);

        let plugin = Start {
            path: "/conan/qt/plugins/platforms/libqxcb.so".into(),
            dynamic: read(&library(&["libA.so.1", "libXcb.so.1"], "libqxcb.so", None)).unwrap(),
        };
        machine.0.insert("/conan/b/lib/libXcb.so.1".into(), library(&[], "libXcb.so.1", None));
        walk.add(&[plugin], &dirs, &is_system, &mut machine);
        assert_eq!(walk.libraries.len(), 5, "only the new one is added");
        assert_eq!(walk.libraries[4].file_name, "libXcb.so.1");
    }

    #[test]
    fn a_library_of_another_processor_or_no_library_is_passed_over() {
        let mut machine = Machine(
            [
                (
                    "/first/libz.so.1",
                    build(&Spec {
                        class: Class::Elf32,
                        machine: 3,
                        ..x86_64(&[], Some("libz.so.1"))
                    }),
                ),
                ("/second/libz.so.1", b"INPUT(-lz)\n".to_vec()),
                ("/third/libz.so.1", library(&[], "libz.so.1", None)),
            ]
            .into_iter()
            .map(|(path, bytes)| (PathBuf::from(path), bytes))
            .collect(),
        );
        let dirs = ["/first", "/second", "/third"].map(PathBuf::from);
        let mut walk = Walk::default();
        walk.add(&[start("/bin/app", &["libz.so.1"])], &dirs, &|_| false, &mut machine);
        assert_eq!(walk.libraries[0].path, Path::new("/third/libz.so.1"));
    }

    #[test]
    fn origin_and_other_tokens_of_run_paths() {
        let origin = Path::new("/b/lib");
        assert_eq!(expanded("$ORIGIN/../x", origin), Some("/b/lib/../x".into()));
        assert_eq!(expanded("${ORIGIN}", origin), Some("/b/lib".into()));
        assert_eq!(expanded("$LIB/x", origin), None);
        assert_eq!(expanded("lib", origin), None);
        assert_eq!(expanded("/opt/lib", origin), Some("/opt/lib".into()));
    }
}
