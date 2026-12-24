//! Which archive format a file is, from its first bytes. The name of the file
//! or of its URL is not trusted: a mirror may serve a `.tar.xz` as `.tgz`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Tar,
    Gzip,
    Xz,
    Bzip2,
    Zstd,
    Zip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detected {
    Known(Format),
    /// A format that is recognized but that fracht does not unpack.
    Unsupported(&'static str),
    Unknown,
}

impl Format {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Tar => "an uncompressed tar archive (.tar)",
            Self::Gzip => "gzip-compressed (.tar.gz)",
            Self::Xz => "xz-compressed (.tar.xz)",
            Self::Bzip2 => "bzip2-compressed (.tar.bz2)",
            Self::Zstd => "zstd-compressed (.tar.zst)",
            Self::Zip => "a zip archive (.zip)",
        }
    }
}

const MAGIC: &[(&[u8], Detected)] = &[
    (b"\x1f\x8b", Detected::Known(Format::Gzip)),
    (b"\xfd7zXZ\x00", Detected::Known(Format::Xz)),
    (b"\x28\xb5\x2f\xfd", Detected::Known(Format::Zstd)),
    (b"PK\x03\x04", Detected::Known(Format::Zip)),
    (b"PK\x05\x06", Detected::Known(Format::Zip)),
    (b"7z\xbc\xaf\x27\x1c", Detected::Unsupported("a 7-Zip archive (.7z)")),
    (b"Rar!\x1a\x07", Detected::Unsupported("a RAR archive (.rar)")),
    (b"LZIP", Detected::Unsupported("lzip-compressed (.tar.lz)")),
    (b"\x1f\x9d", Detected::Unsupported("compress-compressed (.tar.Z)")),
    (b"\x04\x22\x4d\x18", Detected::Unsupported("lz4-compressed (.tar.lz4)")),
];

pub fn detect(bytes: &[u8]) -> Detected {
    if let Some((_, detected)) = MAGIC.iter().find(|(magic, _)| bytes.starts_with(magic)) {
        return *detected;
    }
    // A zstd skippable frame, which some tools put before the data.
    if matches!(bytes, [0x50..=0x5f, 0x2a, 0x4d, 0x18, ..]) {
        return Detected::Known(Format::Zstd);
    }
    // Every bzip2 stream starts with "BZh", the block size 1 to 9 and the
    // first block's magic number.
    if bytes.starts_with(b"BZh") && bytes.get(3).is_some_and(|size| (b'1'..=b'9').contains(size)) {
        return Detected::Known(Format::Bzip2);
    }
    if bytes.get(257..262) == Some(b"ustar") {
        return Detected::Known(Format::Tar);
    }
    Detected::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_told_by_their_first_bytes() {
        let cases: [(&[u8], Detected); 8] = [
            (b"\x1f\x8b\x08\x00", Detected::Known(Format::Gzip)),
            (b"\xfd7zXZ\x00\x00\x04", Detected::Known(Format::Xz)),
            (b"BZh91AY&SY", Detected::Known(Format::Bzip2)),
            (b"\x28\xb5\x2f\xfd\x00", Detected::Known(Format::Zstd)),
            (b"PK\x03\x04\x14\x00", Detected::Known(Format::Zip)),
            (b"PK\x05\x06\x00\x00", Detected::Known(Format::Zip)),
            (b"7z\xbc\xaf\x27\x1c\x00", Detected::Unsupported("a 7-Zip archive (.7z)")),
            (b"BZh0", Detected::Unknown),
        ];
        for (bytes, expected) in cases {
            assert_eq!(detect(bytes), expected, "{bytes:?}");
        }
        let mut tar = vec![0; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(detect(&tar), Detected::Known(Format::Tar));
        assert_eq!(detect(b""), Detected::Unknown);
        assert_eq!(detect(b"not an archive"), Detected::Unknown);
    }
}
