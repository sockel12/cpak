//! A reader for zip archives, which holds the whole file in memory. It
//! takes the central directory as the truth about the entries, checks it
//! against each local header and checks each entry's CRC-32. It reads stored
//! and deflated entries and zip64, and refuses encryption, other methods,
//! archives in parts and archives with data in front of the zip.

use std::io::{self, Read};
use std::ops::Range;

use flate2::Crc;
use flate2::read::DeflateDecoder;

use super::{ArchiveError, Collector, read_all};

const END: &[u8; 4] = b"PK\x05\x06";
const END64: &[u8; 4] = b"PK\x06\x06";
const LOCATOR64: &[u8; 4] = b"PK\x06\x07";
const CENTRAL: &[u8; 4] = b"PK\x01\x02";
const LOCAL: &[u8; 4] = b"PK\x03\x04";

const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// Traditional encryption, strong encryption and masked headers.
const ENCRYPTED: u16 = 1 | 1 << 6 | 1 << 13;
/// A symbolic link's target is a path.
const LINK_TARGET_MAX: u64 = 4096;
const UNIX: u8 = 3;
const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFLNK: u32 = 0o120_000;
const DOS_DIRECTORY: u32 = 0x10;

fn damaged(what: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> ArchiveError {
    ArchiveError::Damaged(io::Error::new(io::ErrorKind::InvalidData, what))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn truncated<T>(value: Option<T>) -> Result<T, ArchiveError> {
    value.ok_or_else(|| damaged("the zip archive is truncated"))
}

/// Where the central directory is.
#[derive(Debug, PartialEq, Eq)]
struct Directory {
    entries: u64,
    size: u64,
    offset: u64,
    /// Where the directory's own records start; local data lies before it.
    end: usize,
}

/// Finds the end-of-central-directory record: the last one that is followed
/// by exactly its comment, so that the comment of an archive cannot pose as one.
fn locate(bytes: &[u8]) -> Result<Directory, ArchiveError> {
    let Some(last) = bytes.len().checked_sub(22) else {
        return Err(damaged("the file is too short to be a zip archive"));
    };
    let first = last.saturating_sub(usize::from(u16::MAX));
    for at in (first..=last).rev() {
        if bytes.get(at..at + 4) != Some(END) {
            continue;
        }
        let comment = truncated(u16_at(bytes, at + 20))?;
        if at + 22 + usize::from(comment) == bytes.len() {
            return directory(bytes, at);
        }
    }
    Err(damaged("the zip archive has no end of central directory: it is truncated or not a zip"))
}

fn directory(bytes: &[u8], at: usize) -> Result<Directory, ArchiveError> {
    let (disk, directory_disk) = (u16_at(bytes, at + 4), u16_at(bytes, at + 6));
    let entries = u64::from(truncated(u16_at(bytes, at + 10))?);
    let size = u64::from(truncated(u32_at(bytes, at + 12))?);
    let offset = u64::from(truncated(u32_at(bytes, at + 16))?);
    let wide = entries == u64::from(u16::MAX)
        || size == u64::from(u32::MAX)
        || offset == u64::from(u32::MAX);
    let locator = at.checked_sub(20).filter(|from| bytes.get(*from..*from + 4) == Some(LOCATOR64));
    let found = match locator {
        Some(from) if wide => zip64_directory(bytes, from)?,
        _ => {
            if disk != Some(0) || directory_disk != Some(0) {
                return Err(damaged("a zip archive in several parts is not supported"));
            }
            Directory { entries, size, offset, end: at }
        }
    };
    Ok(found)
}

fn zip64_directory(bytes: &[u8], locator: usize) -> Result<Directory, ArchiveError> {
    if truncated(u32_at(bytes, locator + 16))? != 1 || truncated(u32_at(bytes, locator + 4))? != 0 {
        return Err(damaged("a zip archive in several parts is not supported"));
    }
    let record = truncated(u64_at(bytes, locator + 8))?;
    let record =
        usize::try_from(record).map_err(|_| damaged("the zip64 record is out of range"))?;
    if bytes.get(record..record.saturating_add(4)) != Some(END64) {
        return Err(damaged("the zip64 end of central directory record is missing"));
    }
    if truncated(u32_at(bytes, record + 16))? != 0 || truncated(u32_at(bytes, record + 20))? != 0 {
        return Err(damaged("a zip archive in several parts is not supported"));
    }
    Ok(Directory {
        entries: truncated(u64_at(bytes, record + 32))?,
        size: truncated(u64_at(bytes, record + 40))?,
        offset: truncated(u64_at(bytes, record + 48))?,
        end: record,
    })
}

/// One entry of the central directory.
#[derive(Debug, PartialEq, Eq)]
struct Member {
    raw_name: Vec<u8>,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
    host: u8,
    attributes: u32,
}

fn members(directory: &[u8], count: u64) -> Result<Vec<Member>, ArchiveError> {
    let mut members = Vec::new();
    let mut at = 0;
    for _ in 0..count {
        if directory.get(at..at + 4) != Some(CENTRAL) {
            return Err(damaged("the central directory of the zip archive is damaged"));
        }
        let name_len = usize::from(truncated(u16_at(directory, at + 28))?);
        let extra_len = usize::from(truncated(u16_at(directory, at + 30))?);
        let comment_len = usize::from(truncated(u16_at(directory, at + 32))?);
        let name_at = at + 46;
        let extra_at = name_at + name_len;
        let next = extra_at + extra_len + comment_len;
        let raw_name = truncated(directory.get(name_at..extra_at))?.to_vec();
        let extra = truncated(directory.get(extra_at..extra_at + extra_len))?;
        truncated(directory.get(..next))?;

        let mut member = Member {
            raw_name,
            flags: truncated(u16_at(directory, at + 8))?,
            method: truncated(u16_at(directory, at + 10))?,
            crc: truncated(u32_at(directory, at + 16))?,
            compressed: u64::from(truncated(u32_at(directory, at + 20))?),
            size: u64::from(truncated(u32_at(directory, at + 24))?),
            offset: u64::from(truncated(u32_at(directory, at + 42))?),
            host: truncated(directory.get(at + 5).copied())?,
            attributes: truncated(u32_at(directory, at + 38))?,
        };
        zip64_extra(&mut member, extra)?;
        members.push(member);
        at = next;
    }
    Ok(members)
}

/// The sizes and the offset that did not fit into 32 bits, in this order, and
/// only those that the record marks with all ones.
fn zip64_extra(member: &mut Member, extra: &[u8]) -> Result<(), ArchiveError> {
    let mut rest = extra;
    while let (Some(id), Some(len)) = (u16_at(rest, 0), u16_at(rest, 2)) {
        let body = truncated(rest.get(4..4 + usize::from(len)))?;
        rest = &rest[4 + usize::from(len)..];
        if id != 1 {
            continue;
        }
        let mut at = 0;
        for field in [&mut member.size, &mut member.compressed, &mut member.offset] {
            if *field == u64::from(u32::MAX) {
                *field = truncated(u64_at(body, at))?;
                at += 8;
            }
        }
    }
    Ok(())
}

/// The compressed bytes of an entry, after checking its local header against
/// the central directory.
fn local_data(bytes: &[u8], member: &Member, limit: usize) -> Result<Range<usize>, ArchiveError> {
    let mismatch = || {
        let name = String::from_utf8_lossy(&member.raw_name);
        damaged(format!("the local header of `{name}` disagrees with the central directory"))
    };
    let at = usize::try_from(member.offset).map_err(|_| mismatch())?;
    if bytes.get(at..at.saturating_add(4)) != Some(LOCAL) {
        return Err(mismatch());
    }
    let name_len = usize::from(truncated(u16_at(bytes, at + 26))?);
    let extra_len = usize::from(truncated(u16_at(bytes, at + 28))?);
    let name = truncated(bytes.get(at + 30..at + 30 + name_len))?;
    if name != member.raw_name
        || truncated(u16_at(bytes, at + 8))? != member.method
        || truncated(u16_at(bytes, at + 6))? & ENCRYPTED != member.flags & ENCRYPTED
    {
        return Err(mismatch());
    }
    let start = at + 30 + name_len + extra_len;
    let end = usize::try_from(member.compressed)
        .ok()
        .and_then(|compressed| start.checked_add(compressed))
        .filter(|end| *end <= limit)
        .ok_or_else(|| {
            damaged("an entry of the zip archive reaches beyond its central directory")
        })?;
    Ok(start..end)
}

fn contents(data: &[u8], member: &Member, path: &str) -> Result<Vec<u8>, ArchiveError> {
    let contents = match member.method {
        STORED => {
            if data.len() as u64 != member.size {
                return Err(damaged(format!("the size of `{path}` in the zip archive is wrong")));
            }
            read_all(&mut &*data, path)?
        }
        // One byte more than the size, to tell an entry that is too long
        // from one that is just right, and to stop it there.
        _ => read_all(&mut DeflateDecoder::new(data).take(member.size.saturating_add(1)), path)?,
    };
    if contents.len() as u64 != member.size {
        return Err(damaged(format!("the size of `{path}` in the zip archive is wrong")));
    }
    let mut crc = Crc::new();
    crc.update(&contents);
    if crc.sum() != member.crc {
        return Err(damaged(format!("the checksum of `{path}` in the zip archive does not match")));
    }
    Ok(contents)
}

#[derive(PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Symlink,
    Other,
}

fn kind(member: &Member, path_ends_in_slash: bool) -> Kind {
    if member.host == UNIX {
        match (member.attributes >> 16) & S_IFMT {
            S_IFDIR => return Kind::Directory,
            S_IFLNK => return Kind::Symlink,
            0 | S_IFREG => {}
            _ => return Kind::Other,
        }
    }
    if path_ends_in_slash || (member.attributes & DOS_DIRECTORY != 0 && member.size == 0) {
        return Kind::Directory;
    }
    Kind::File
}

pub(super) fn read(bytes: &[u8], collector: &mut Collector) -> Result<(), ArchiveError> {
    let found = locate(bytes)?;
    if found.entries > collector.bounds.entries as u64 {
        return Err(ArchiveError::TooManyEntries(collector.bounds.limit));
    }
    let end = found
        .offset
        .checked_add(found.size)
        .and_then(|end| usize::try_from(end).ok())
        .filter(|end| *end <= found.end)
        .ok_or_else(|| damaged("the central directory of the zip archive is out of range"))?;
    // Each record takes at least 46 bytes, which keeps a false count from looping.
    if found.entries > found.size / 46 {
        return Err(damaged("the central directory of the zip archive is damaged"));
    }
    let start = end - found.size as usize;
    let members = members(truncated(bytes.get(start..end))?, found.entries)?;

    for member in &members {
        let name = std::str::from_utf8(&member.raw_name)
            .map_err(|_| damaged("an entry of the zip archive has a name that is not UTF-8"))?;
        if name.contains(['\\', '\0']) {
            return Err(ArchiveError::UnsafePath(name.to_owned()));
        }
        let path = name.trim_end_matches('/');
        collector.begin(path)?;
        if member.flags & ENCRYPTED != 0 {
            return Err(ArchiveError::Encrypted(path.to_owned()));
        }
        let kind = kind(member, name.ends_with('/'));
        if kind == Kind::Directory {
            continue;
        }
        if kind == Kind::Other {
            collector.other(path)?;
            continue;
        }
        if !matches!(member.method, STORED | DEFLATED) {
            return Err(ArchiveError::ZipMethod { path: path.to_owned(), method: member.method });
        }
        if kind == Kind::Symlink && member.size > LINK_TARGET_MAX {
            return Err(damaged(format!("the target of the link `{path}` is too long")));
        }
        let data = truncated(bytes.get(local_data(bytes, member, start)?))?;
        collector.admit(member.size)?;
        let contents = contents(data, member, path)?;
        if kind == Kind::Symlink {
            let target = String::from_utf8_lossy(&contents).into_owned();
            collector.link(path.to_owned(), Some(target), true)?;
        } else {
            let executable = member.host == UNIX && (member.attributes >> 16) & 0o111 != 0;
            collector.file(path.to_owned(), contents, executable);
        }
    }
    Ok(())
}
