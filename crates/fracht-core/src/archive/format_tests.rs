//! Tests of the formats other than gzip. The archives in `tests/archives/`
//! were made from invented files with the system tools, in a directory of
//! the files `widget-1.0/include/widget.h`, `widget-1.0/src/widget.c`,
//! `widget-1.0/run.sh` (mode 755) and the symbolic link
//! `widget-1.0/include/alias.h -> widget.h`:
//!
//! - `good.tar`: `tar --format ustar -cf good.tar <those four paths>`
//! - `good.tar.xz`, `.bz2`, `.zst`: `xz -9e`, `bzip2 -9` and `zstd -19 -C` of `good.tar`
//! - `good.zip`: `zip -X -y -r good.zip <the same paths>`
//! - `encrypted.zip`: `zip -X -P secret -r encrypted.zip widget-1.0/src/widget.c`
//! - `evil.tar`, `evil.tar.*`, `evil.zip`: `widget-1.0/ok.txt` and
//!   `widget-1.0/../../escape.txt`, written with Python's `tarfile` and
//!   `zipfile`, which do not refuse such a name, compressed as above
//! - `bomb.tar.*`: a tar of `widget-1.0/ok.txt` followed by 8 MiB of zeros,
//!   compressed as above
//! - `bigdict.tar.xz`: `good.tar.xz` with the LZMA2 dictionary property of the
//!   block header set to 2 GiB and the header's CRC-32 recomputed
//! - `bigwindow.tar.zst`: `zstd -19 --long=30 --zstd=wlog=30` of `good.tar`
//!   read from a pipe, so that the window is not shrunk to the input

use std::io::Write;

use flate2::Compression;
use flate2::write::{DeflateEncoder, GzEncoder};

use super::*;

const GOOD_TAR: &[u8] = include_bytes!("../../tests/archives/good.tar");
const GOOD_XZ: &[u8] = include_bytes!("../../tests/archives/good.tar.xz");
const GOOD_BZ2: &[u8] = include_bytes!("../../tests/archives/good.tar.bz2");
const GOOD_ZST: &[u8] = include_bytes!("../../tests/archives/good.tar.zst");
const GOOD_ZIP: &[u8] = include_bytes!("../../tests/archives/good.zip");
const ENCRYPTED_ZIP: &[u8] = include_bytes!("../../tests/archives/encrypted.zip");
const EVIL: [&[u8]; 4] = [
    include_bytes!("../../tests/archives/evil.tar.xz"),
    include_bytes!("../../tests/archives/evil.tar.bz2"),
    include_bytes!("../../tests/archives/evil.tar.zst"),
    include_bytes!("../../tests/archives/evil.zip"),
];
const BOMBS: [&[u8]; 3] = [
    include_bytes!("../../tests/archives/bomb.tar.xz"),
    include_bytes!("../../tests/archives/bomb.tar.bz2"),
    include_bytes!("../../tests/archives/bomb.tar.zst"),
];
const BIG_DICTIONARY: &[u8] = include_bytes!("../../tests/archives/bigdict.tar.xz");
const BIG_WINDOW: &[u8] = include_bytes!("../../tests/archives/bigwindow.tar.zst");

fn gzip(tar: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(tar).unwrap();
    gz.finish().unwrap()
}

/// Every archive of the same files, by its name.
fn goods() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("tar", GOOD_TAR.to_vec()),
        ("tar.gz", gzip(GOOD_TAR)),
        ("tar.xz", GOOD_XZ.to_vec()),
        ("tar.bz2", GOOD_BZ2.to_vec()),
        ("tar.zst", GOOD_ZST.to_vec()),
        ("zip", GOOD_ZIP.to_vec()),
    ]
}

fn upstream(bytes: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    unpack_upstream(bytes)
}

fn small(bytes: u64, entries: usize) -> Bounds {
    Bounds { limit: Limit::Pinned, bytes, entries }
}

fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

mod zip_writer {
    use super::*;

    pub struct Member {
        pub name: String,
        pub method: u16,
        pub flags: u16,
        pub local_method: Option<u16>,
        pub local_name: Option<String>,
        pub unix_mode: u32,
        pub compressed: Vec<u8>,
        pub size: u64,
        pub crc: u32,
    }

    impl Member {
        pub fn stored(name: &str, contents: &[u8]) -> Self {
            Self {
                name: name.to_owned(),
                method: 0,
                flags: 0,
                local_method: None,
                local_name: None,
                unix_mode: 0o100_644,
                compressed: contents.to_vec(),
                size: contents.len() as u64,
                crc: crc(contents),
            }
        }

        pub fn deflated(name: &str, contents: &[u8]) -> Self {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(contents).unwrap();
            Self {
                method: 8,
                compressed: encoder.finish().unwrap(),
                ..Self::stored(name, contents)
            }
        }

        pub fn link(name: &str, target: &str) -> Self {
            Self { unix_mode: 0o120_777, ..Self::stored(name, target.as_bytes()) }
        }
    }

    pub fn crc(contents: &[u8]) -> u32 {
        let mut crc = flate2::Crc::new();
        crc.update(contents);
        crc.sum()
    }

    fn put16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put64(out: &mut Vec<u8>, value: u64) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    pub fn zip(members: &[Member], zip64: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut offsets = Vec::new();
        for member in members {
            offsets.push(out.len() as u64);
            out.extend_from_slice(b"PK\x03\x04");
            put16(&mut out, 20);
            put16(&mut out, member.flags);
            put16(&mut out, member.local_method.unwrap_or(member.method));
            put32(&mut out, 0);
            put32(&mut out, member.crc);
            put32(&mut out, member.compressed.len() as u32);
            put32(&mut out, member.size as u32);
            let name = member.local_name.as_ref().unwrap_or(&member.name);
            put16(&mut out, name.len() as u16);
            put16(&mut out, 0);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&member.compressed);
        }
        let directory = out.len() as u64;
        for (member, offset) in members.iter().zip(&offsets) {
            out.extend_from_slice(b"PK\x01\x02");
            put16(&mut out, 3 << 8 | 30);
            put16(&mut out, 20);
            put16(&mut out, member.flags);
            put16(&mut out, member.method);
            put32(&mut out, 0);
            put32(&mut out, member.crc);
            let mut extra = Vec::new();
            if zip64 {
                put32(&mut out, u32::MAX);
                put32(&mut out, u32::MAX);
                put64(&mut extra, member.size);
                put64(&mut extra, member.compressed.len() as u64);
                put64(&mut extra, *offset);
            } else {
                put32(&mut out, member.compressed.len() as u32);
                put32(&mut out, member.size as u32);
            }
            put16(&mut out, member.name.len() as u16);
            put16(&mut out, if zip64 { extra.len() as u16 + 4 } else { 0 });
            put16(&mut out, 0);
            put16(&mut out, 0);
            put16(&mut out, 0);
            put32(&mut out, member.unix_mode << 16);
            put32(&mut out, if zip64 { u32::MAX } else { *offset as u32 });
            out.extend_from_slice(member.name.as_bytes());
            if zip64 {
                put16(&mut out, 1);
                put16(&mut out, extra.len() as u16);
                out.extend_from_slice(&extra);
            }
        }
        let size = out.len() as u64 - directory;
        if zip64 {
            let record = out.len() as u64;
            out.extend_from_slice(b"PK\x06\x06");
            put64(&mut out, 44);
            put16(&mut out, 45);
            put16(&mut out, 45);
            put32(&mut out, 0);
            put32(&mut out, 0);
            put64(&mut out, members.len() as u64);
            put64(&mut out, members.len() as u64);
            put64(&mut out, size);
            put64(&mut out, directory);
            out.extend_from_slice(b"PK\x06\x07");
            put32(&mut out, 0);
            put64(&mut out, record);
            put32(&mut out, 1);
        }
        out.extend_from_slice(b"PK\x05\x06");
        put16(&mut out, 0);
        put16(&mut out, 0);
        put16(&mut out, if zip64 { u16::MAX } else { members.len() as u16 });
        put16(&mut out, if zip64 { u16::MAX } else { members.len() as u16 });
        put32(&mut out, if zip64 { u32::MAX } else { size as u32 });
        put32(&mut out, if zip64 { u32::MAX } else { directory as u32 });
        put16(&mut out, 0);
        out
    }
}

use zip_writer::{Member, zip};

#[test]
fn every_format_unpacks_to_the_same_files() {
    let mut reference = None;
    for (name, bytes) in goods() {
        let entries = sorted(upstream(&bytes).unwrap_or_else(|error| panic!("{name}: {error}")));
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "widget-1.0/include/alias.h",
                "widget-1.0/include/widget.h",
                "widget-1.0/run.sh",
                "widget-1.0/src/widget.c"
            ],
            "{name}"
        );
        assert_eq!(entries[0].contents, entries[1].contents, "{name}: the link is a copy");
        let executable: Vec<bool> = entries.iter().map(|entry| entry.executable).collect();
        assert_eq!(executable, [false, false, true, false], "{name}");
        assert_eq!(entries[3].contents, b"#include \"widget.h\"\nint widget(void) { return 7; }\n");
        assert_eq!(reference.get_or_insert(entries.clone()), &entries, "{name}");

        let stripped = strip_prefix(entries.clone(), "widget-1.0").unwrap();
        assert_eq!(stripped[2].path, "run.sh", "{name}");
        assert!(strip_prefix(entries.clone(), "widget-2.0").is_none(), "{name}");
        assert_eq!(without_wrapping_dir(entries)[3].path, "src/widget.c", "{name}");
    }
}

#[test]
fn links_are_refused_where_the_archive_must_be_a_package_in_every_format() {
    for (name, bytes) in goods() {
        match unpack_pinned(&bytes) {
            Err(ArchiveError::UnsupportedEntry(path)) => {
                assert!(path.ends_with("alias.h"), "{name}")
            }
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn a_path_that_leaves_the_directory_is_refused_in_every_format() {
    for bytes in EVIL {
        for result in [upstream(bytes), unpack_pinned(bytes)] {
            match result {
                Err(ArchiveError::UnsafePath(path)) => assert!(path.contains("escape.txt")),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn a_truncated_archive_is_damaged_in_every_format() {
    for (name, bytes) in goods() {
        if name == "tar" {
            continue;
        }
        for cut in [bytes.len() / 2, bytes.len() - 4, bytes.len() - 1] {
            let result = upstream(&bytes[..cut]);
            assert!(
                matches!(result, Err(ArchiveError::Damaged(_))),
                "{name} cut at {cut}: {result:?}"
            );
        }
    }
}

fn damaged_message(bytes: &[u8]) -> String {
    match upstream(bytes) {
        Err(ArchiveError::Damaged(error)) => error.to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_checksum_that_does_not_match_is_found_in_every_format() {
    // xz: the 8 bytes of CRC-64 before the index, which the footer sizes.
    let mut xz = GOOD_XZ.to_vec();
    let footer = xz.len() - 12;
    let backward = u32::from_le_bytes(xz[footer + 4..footer + 8].try_into().unwrap());
    let check = footer - (backward as usize + 1) * 4 - 8;
    xz[check] ^= 1;
    assert_eq!(damaged_message(&xz), "invalid block checksum");

    // bzip2: the CRC of the first block follows the magic number of its header.
    let mut bz2 = GOOD_BZ2.to_vec();
    bz2[10] ^= 1;
    assert_eq!(damaged_message(&bz2), "bzip2: invalid data");

    // zstd: the content checksum is the last 4 bytes of the frame.
    let mut zst = GOOD_ZST.to_vec();
    *zst.last_mut().unwrap() ^= 1;
    assert_eq!(damaged_message(&zst), "the zstd checksum does not match");

    // zip: the CRC-32 in the central directory.
    let mut zip = GOOD_ZIP.to_vec();
    let central = zip.windows(4).position(|window| window == b"PK\x01\x02").unwrap();
    zip[central + 16] ^= 1;
    assert!(damaged_message(&zip).contains("checksum of"), "{}", damaged_message(&zip));
}

#[test]
fn a_decompression_bomb_is_stopped_by_the_bound_not_measured_afterwards() {
    for (at, bomb) in BOMBS.iter().enumerate() {
        assert!(upstream(bomb).is_ok(), "{at}: a valid tar with padding");
        let result = read_archive(bomb, Links::Copy, small(64 * 1024, 100));
        assert!(matches!(result, Err(ArchiveError::TooLarge(_))), "{at}: {result:?}");
    }
}

#[test]
fn a_dictionary_or_window_larger_than_allowed_is_refused_before_it_is_allocated() {
    for bytes in [BIG_DICTIONARY, BIG_WINDOW] {
        match upstream(bytes) {
            Err(error @ ArchiveError::TooMuchMemory(_)) => {
                assert!(error.to_string().contains("more memory to decompress"), "{error}");
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn the_declared_size_of_a_file_counts_before_it_is_read() {
    for (name, bytes) in goods() {
        let result = read_archive(&bytes, Links::Copy, small(100, 100));
        assert!(matches!(result, Err(ArchiveError::TooLarge(_))), "{name}: {result:?}");
        let result = read_archive(&bytes, Links::Copy, small(1 << 20, 3));
        assert!(matches!(result, Err(ArchiveError::TooManyEntries(_))), "{name}: {result:?}");
    }
}

#[test]
fn a_zip_entry_that_claims_to_be_huge_is_refused_without_reading_it() {
    let mut claim = Member::stored("big.bin", b"tiny");
    claim.size = 1 << 40;
    let result = upstream(&zip(&[claim], true));
    assert!(matches!(result, Err(ArchiveError::TooLarge(_))), "{result:?}");
}

#[test]
fn a_zip_entry_longer_than_it_says_is_stopped_at_its_size() {
    let mut member = Member::deflated("a.bin", &vec![0; 4 << 20]);
    member.size = 10;
    let error = damaged_message(&zip(&[member], false));
    assert!(error.contains("size of `a.bin`"), "{error}");
}

#[test]
fn zip64_archives_are_read() {
    let members = [Member::deflated("p/a.txt", b"alpha"), Member::stored("p/b.txt", b"beta")];
    for wide in [false, true] {
        let entries = upstream(&zip(&members, wide)).unwrap();
        assert_eq!(entries.len(), 2, "zip64: {wide}");
        assert_eq!(entries[1].contents, b"beta");
    }
}

#[test]
fn zip_names_that_escape_repeat_or_differ_only_by_case_are_refused() {
    for name in ["../x", "a/../../b", "/etc/passwd", "a\\b", "./a"] {
        let result = upstream(&zip(&[Member::stored(name, b"x")], false));
        assert!(matches!(result, Err(ArchiveError::UnsafePath(_))), "{name}: {result:?}");
    }
    let twice = [Member::stored("a.txt", b"1"), Member::stored("a.txt", b"2")];
    assert!(matches!(upstream(&zip(&twice, false)), Err(ArchiveError::Duplicate(_))));
    let cased = [Member::stored("p/A.h", b"1"), Member::stored("p/a.h", b"2")];
    assert!(matches!(upstream(&zip(&cased, false)), Err(ArchiveError::CaseConflict(_, _))));
}

#[test]
fn zip_symbolic_links_follow_the_rules_of_tar_links() {
    let members = [
        Member::stored("p/include/real.h", b"abc"),
        Member::link("p/src/alias.h", "../include/real.h"),
        Member::link("p/escape.h", "../../etc/passwd"),
        Member::link("p/absolute.h", "/etc/passwd"),
        Member::link("p/dangling.h", "nowhere.h"),
    ];
    let bytes = zip(&members, false);
    let entries = sorted(upstream(&bytes).unwrap());
    let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["p/include/real.h", "p/src/alias.h"]);
    assert_eq!(entries[1].contents, b"abc");
    assert!(matches!(unpack_pinned(&bytes), Err(ArchiveError::UnsupportedEntry(_))));
}

#[test]
fn a_zip_entry_that_is_a_device_or_a_directory_is_left_out_or_refused() {
    let mut device = Member::stored("p/null", b"");
    device.unix_mode = 0o020_666;
    let directory = Member { unix_mode: 0o040_755, ..Member::stored("p/d/", b"") };
    let members = [Member::stored("p/a.txt", b"a"), directory, device];
    let bytes = zip(&members, false);
    assert_eq!(upstream(&bytes).unwrap().len(), 1);
    assert!(matches!(unpack_pinned(&bytes), Err(ArchiveError::UnsupportedEntry(_))));
}

#[test]
fn a_zip_entry_in_another_method_or_encrypted_is_a_clear_error() {
    let mut bzip2 = Member::stored("a.txt", b"x");
    bzip2.method = 12;
    match upstream(&zip(&[bzip2], false)) {
        Err(error @ ArchiveError::ZipMethod { method: 12, .. }) => {
            assert!(error.to_string().contains("method 12"), "{error}");
        }
        other => panic!("{other:?}"),
    }
    match upstream(ENCRYPTED_ZIP) {
        Err(error @ ArchiveError::Encrypted(_)) => {
            assert!(error.to_string().starts_with("`widget-1.0/src/widget.c` in the zip archive"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_zip_whose_local_headers_disagree_with_its_central_directory_is_refused() {
    let mut name = Member::stored("a.txt", b"x");
    name.local_name = Some("b.txt".to_owned());
    let mut method = Member::deflated("a.txt", b"x");
    method.local_method = Some(0);
    for member in [name, method] {
        let error = damaged_message(&zip(&[member], false));
        assert!(error.contains("disagrees with the central directory"), "{error}");
    }
}

#[test]
fn a_zip_with_a_central_directory_that_cannot_be_is_damaged() {
    let good = zip(&[Member::stored("a.txt", b"x")], false);
    let mut wrong_count = good.clone();
    let end = wrong_count.len() - 22;
    wrong_count[end + 10] = 9;
    wrong_count[end + 8] = 9;
    assert!(matches!(upstream(&wrong_count), Err(ArchiveError::Damaged(_))));
    assert!(matches!(upstream(b"PK\x03\x04 and nothing else"), Err(ArchiveError::Damaged(_))));
    let mut data = zip(&[Member::stored("a.txt", b"x")], false);
    let comment = data.len() - 2;
    data[comment] = 50;
    assert!(
        matches!(upstream(&data), Err(ArchiveError::Damaged(_))),
        "a comment that is not there"
    );
}

#[test]
fn a_zip_that_pretends_to_end_in_its_comment_is_read_by_its_real_end() {
    let mut bytes = zip(&[Member::stored("a.txt", b"x")], false);
    let comment = b"PK\x05\x06 this is not the end";
    let len = bytes.len();
    bytes[len - 2..].copy_from_slice(&(comment.len() as u16).to_le_bytes());
    bytes.extend_from_slice(comment);
    assert_eq!(upstream(&bytes).unwrap()[0].contents, b"x");
}

mod several_streams {
    use super::*;

    // `split-<where>.tar.<format>` is `good.tar` cut at byte 1024 (the
    // boundary of two entries) or 600 (inside the first file), each part
    // compressed on its own with the tool of the format, and the compressed
    // parts concatenated, as `pbzip2` and `pzstd` write them.
    // `skippable-first.tar.zst` is `good.tar.zst` behind a zstd skippable frame.
    const SPLITS: [(&str, &[u8], &[u8]); 4] = [
        (
            "gzip",
            include_bytes!("../../tests/archives/split-boundary.tar.gz"),
            include_bytes!("../../tests/archives/split-inside.tar.gz"),
        ),
        (
            "xz",
            include_bytes!("../../tests/archives/split-boundary.tar.xz"),
            include_bytes!("../../tests/archives/split-inside.tar.xz"),
        ),
        (
            "bzip2",
            include_bytes!("../../tests/archives/split-boundary.tar.bz2"),
            include_bytes!("../../tests/archives/split-inside.tar.bz2"),
        ),
        (
            "zstd",
            include_bytes!("../../tests/archives/split-boundary.tar.zst"),
            include_bytes!("../../tests/archives/split-inside.tar.zst"),
        ),
    ];
    const SKIPPABLE_FIRST: &[u8] = include_bytes!("../../tests/archives/skippable-first.tar.zst");

    fn whole(format: &str) -> Vec<Entry> {
        let good = match format {
            "gzip" => gzip(GOOD_TAR),
            "xz" => GOOD_XZ.to_vec(),
            "bzip2" => GOOD_BZ2.to_vec(),
            _ => GOOD_ZST.to_vec(),
        };
        sorted(upstream(&good).unwrap())
    }

    #[test]
    fn streams_cut_between_two_entries_or_inside_one_unpack_everything() {
        for (format, boundary, inside) in SPLITS {
            for (cut, bytes) in [("between entries", boundary), ("inside an entry", inside)] {
                let entries =
                    upstream(bytes).unwrap_or_else(|error| panic!("{format} cut {cut}: {error}"));
                assert_eq!(sorted(entries), whole(format), "{format} cut {cut}");
            }
        }
    }

    #[test]
    fn zeros_after_the_last_stream_are_padding_and_anything_else_is_an_error() {
        for (format, boundary, _) in SPLITS {
            let mut padded = boundary.to_vec();
            padded.extend_from_slice(&[0; 64]);
            assert_eq!(sorted(upstream(&padded).unwrap()), whole(format), "{format}");

            let mut trailing = boundary.to_vec();
            trailing.extend_from_slice(b"not another stream");
            let error = upstream(&trailing).map(|_| ()).unwrap_err().to_string();
            assert!(
                error.contains("not another") || error.contains("damaged"),
                "{format}: {error}"
            );
        }
        for kind in ["gzip", "bzip2", "zstd"] {
            let (_, boundary, _) = SPLITS.iter().find(|(name, _, _)| *name == kind).unwrap();
            let mut trailing = boundary.to_vec();
            trailing.extend_from_slice(b"not another stream");
            let error = upstream(&trailing).map(|_| ()).unwrap_err().to_string();
            assert!(error.contains(&format!("after the {kind} stream")), "{kind}: {error}");
        }
    }

    #[test]
    fn a_stream_cut_off_inside_the_second_part_is_an_error_not_a_short_tree() {
        for (format, boundary, _) in SPLITS {
            for cut in [boundary.len() - 1, boundary.len() - 12] {
                let result = upstream(&boundary[..cut]);
                assert!(
                    matches!(result, Err(ArchiveError::Damaged(_))),
                    "{format} {cut}: {result:?}"
                );
            }
        }
    }

    #[test]
    fn a_zstd_file_that_starts_with_a_skippable_frame_unpacks() {
        assert_eq!(sorted(upstream(SKIPPABLE_FIRST).unwrap()), whole("zstd"));
    }

    #[test]
    fn a_zstd_frame_that_needs_a_dictionary_is_a_clear_error() {
        // Magic, a frame header with a one byte dictionary id 5, an empty last raw block.
        let frame = [0x28, 0xb5, 0x2f, 0xfd, 0x01, 0x00, 0x05, 0x01, 0x00, 0x00];
        let result = upstream(&frame);
        assert!(matches!(result, Err(ArchiveError::Damaged(_))), "{result:?}");
        let message = result.unwrap_err().to_string();
        assert!(message.contains("dictionary id"), "{message}");
    }
}
