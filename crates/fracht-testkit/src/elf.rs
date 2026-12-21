//! Small x86_64 ELF files with a dynamic section and nothing else, for
//! tests that have fracht read what programs and libraries load. No system
//! can run them.

const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_SONAME: u64 = 14;
const DT_RUNPATH: u64 = 29;
const ET_EXEC: u64 = 2;
const ET_DYN: u64 = 3;
const BASE: u64 = 0x1000;

/// A shared library called `soname` that needs `needed`, found through `runpath`.
pub fn shared_library(soname: &str, needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
    build(ET_DYN, Some(soname), needed, runpath)
}

/// A program that needs `needed`, found through `runpath`.
pub fn program(needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
    build(ET_EXEC, None, needed, runpath)
}

fn build(kind: u64, soname: Option<&str>, needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
    let mut strings = vec![0u8];
    let mut entries = Vec::new();
    let mut add = |tag: u64, text: &str| {
        entries.push((tag, strings.len() as u64));
        strings.extend(text.as_bytes());
        strings.push(0);
    };
    for name in needed {
        add(DT_NEEDED, name);
    }
    if let Some(soname) = soname {
        add(DT_SONAME, soname);
    }
    if let Some(runpath) = runpath {
        add(DT_RUNPATH, runpath);
    }
    let dynamic_offset = 64 + 2 * 56;
    let dynamic_size = (entries.len() + 3) * 16;
    let strings_offset = (dynamic_offset + dynamic_size) as u64;
    let total = strings_offset + strings.len() as u64;

    let mut bytes = vec![0x7f, b'E', b'L', b'F', 2, 1, 1];
    bytes.resize(16, 0);
    let put = |bytes: &mut Vec<u8>, value: u64, size: usize| {
        bytes.extend(&value.to_le_bytes()[..size]);
    };
    for (value, size) in [
        (kind, 2),
        (62, 2),
        (1, 4),
        (0, 8),
        (64, 8),
        (0, 8),
        (0, 4),
        (64, 2),
        (56, 2),
        (2, 2),
        (0, 2),
        (0, 2),
        (0, 2),
    ] {
        put(&mut bytes, value, size);
    }
    for (kind, offset, size) in [(1, 0, total), (2, dynamic_offset as u64, dynamic_size as u64)] {
        for (value, width) in [
            (kind, 4),
            (4, 4),
            (offset, 8),
            (BASE + offset, 8),
            (BASE + offset, 8),
            (size, 8),
            (size, 8),
            (8, 8),
        ] {
            put(&mut bytes, value, width);
        }
    }
    let table = [(DT_STRTAB, BASE + strings_offset), (DT_STRSZ, strings.len() as u64)];
    for (tag, value) in table.into_iter().chain(entries).chain([(0, 0)]) {
        put(&mut bytes, tag, 8);
        put(&mut bytes, value, 8);
    }
    bytes.extend(strings);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fracht_reads_what_is_written() {
        let library =
            fracht_core::elf::read(&shared_library("libA.so.1", &["libB.so.2"], Some("$ORIGIN")));
        let library = library.unwrap();
        assert_eq!(library.soname.as_deref(), Some("libA.so.1"));
        assert_eq!(library.needed, ["libB.so.2"]);
        assert_eq!(library.runpath, ["$ORIGIN"]);
        let program = fracht_core::elf::read(&program(&["libA.so.1", "libc.so.6"], None)).unwrap();
        assert_eq!(program.needed, ["libA.so.1", "libc.so.6"]);
        assert!(program.soname.is_none());
    }
}
