//! Just enough ELF parsing to confirm a binary is static and built for the
//! intended CPU, without depending on the host's `file` tool.

use std::fs;
use std::path::Path;

use crate::shell::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    X86,
    X86_64,
    Aarch64,
}

const PT_INTERP: u32 = 3;

pub fn require_static(path: &Path, expected: Machine) -> Result<()> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let (machine, needs_loader) = inspect(&bytes)
        .ok_or_else(|| format!("{} is not a little-endian ELF file", path.display()))?;
    if machine != expected {
        return Err(format!("{} is built for {machine:?}, not {expected:?}", path.display()).into());
    }
    if needs_loader {
        return Err(
            format!("{} needs a dynamic loader, so it is not static", path.display()).into()
        );
    }
    Ok(())
}

/// Returns the machine and whether the file asks for a dynamic loader.
fn inspect(bytes: &[u8]) -> Option<(Machine, bool)> {
    const LITTLE_ENDIAN: u8 = 1;
    if bytes.get(..4)? != b"\x7fELF" || *bytes.get(5)? != LITTLE_ENDIAN {
        return None;
    }
    let wide = match *bytes.get(4)? {
        1 => false,
        2 => true,
        _ => return None,
    };
    let machine = match u16_at(bytes, 18)? {
        3 => Machine::X86,
        62 => Machine::X86_64,
        183 => Machine::Aarch64,
        _ => return None,
    };
    // Program header table: offset, entry size and count sit at class-specific positions.
    let (table, entry_size, count) = if wide {
        (u64_at(bytes, 32)?, u16_at(bytes, 54)?, u16_at(bytes, 56)?)
    } else {
        (u64::from(u32_at(bytes, 28)?), u16_at(bytes, 42)?, u16_at(bytes, 44)?)
    };
    let table = usize::try_from(table).ok()?;
    let needs_loader = (0..usize::from(count))
        .map(|index| u32_at(bytes, table + index * usize::from(entry_size)))
        .collect::<Option<Vec<_>>>()?
        .contains(&PT_INTERP);
    Some((machine, needs_loader))
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(offset..offset + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elf32(program_header_types: &[u32]) -> Vec<u8> {
        let mut bytes = vec![0u8; 52];
        bytes[..6].copy_from_slice(b"\x7fELF\x01\x01");
        bytes[18..20].copy_from_slice(&3u16.to_le_bytes());
        bytes[28..32].copy_from_slice(&52u32.to_le_bytes());
        bytes[42..44].copy_from_slice(&32u16.to_le_bytes());
        bytes[44..46].copy_from_slice(&(program_header_types.len() as u16).to_le_bytes());
        for kind in program_header_types {
            let mut header = [0u8; 32];
            header[..4].copy_from_slice(&kind.to_le_bytes());
            bytes.extend_from_slice(&header);
        }
        bytes
    }

    #[test]
    fn binary_without_interpreter_is_static() {
        assert_eq!(inspect(&elf32(&[1, 1, 2])), Some((Machine::X86, false)));
    }

    #[test]
    fn interpreter_header_means_dynamic() {
        assert_eq!(inspect(&elf32(&[1, PT_INTERP])), Some((Machine::X86, true)));
    }

    #[test]
    fn other_files_are_rejected() {
        assert_eq!(inspect(b"#!/bin/sh\n"), None);
        assert_eq!(inspect(&elf32(&[1])[..54]), None, "program header cut off");
    }
}
