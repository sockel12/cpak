//! Writes a cpio archive in the "newc" format the Linux kernel unpacks as its
//! initial root filesystem. Done here because the archive needs device nodes,
//! which the host's `cpio` can only create as root.

const DIRECTORY: u32 = 0o040000;
const REGULAR_FILE: u32 = 0o100000;
const CHARACTER_DEVICE: u32 = 0o020000;

#[derive(Default)]
pub struct Archive {
    bytes: Vec<u8>,
    entries: u32,
}

impl Archive {
    pub fn directory(&mut self, path: &str) {
        self.entry(path, DIRECTORY | 0o755, (0, 0), &[]);
    }

    pub fn executable(&mut self, path: &str, contents: &[u8]) {
        self.entry(path, REGULAR_FILE | 0o755, (0, 0), contents);
    }

    pub fn character_device(&mut self, path: &str, major: u32, minor: u32) {
        self.entry(path, CHARACTER_DEVICE | 0o666, (major, minor), &[]);
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.entry("TRAILER!!!", 0, (0, 0), &[]);
        self.bytes
    }

    fn entry(&mut self, path: &str, mode: u32, device: (u32, u32), contents: &[u8]) {
        self.entries += 1;
        let name_size = path.len() as u32 + 1;
        // inode, mode, uid, gid, links, mtime, size, dev major/minor, rdev major/minor, name size, checksum
        let fields = [
            self.entries,
            mode,
            0,
            0,
            1,
            0,
            contents.len() as u32,
            0,
            0,
            device.0,
            device.1,
            name_size,
            0,
        ];
        self.bytes.extend_from_slice(b"070701");
        for field in fields {
            self.bytes.extend_from_slice(format!("{field:08x}").as_bytes());
        }
        self.bytes.extend_from_slice(path.as_bytes());
        self.bytes.push(0);
        self.pad();
        self.bytes.extend_from_slice(contents);
        self.pad();
    }

    /// Header and data each end on a 4-byte boundary.
    fn pad(&mut self) {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_is_header_name_and_data_each_padded_to_four_bytes() {
        let mut archive = Archive::default();
        archive.executable("init", b"hello");
        let bytes = archive.finish();

        assert_eq!(&bytes[..6], b"070701");
        assert_eq!(&bytes[6 + 8..6 + 16], b"000081ed", "mode: regular file, 0755");
        assert_eq!(&bytes[6 + 6 * 8..6 + 7 * 8], b"00000005", "file size");
        let name_start = 6 + 13 * 8;
        assert_eq!(&bytes[name_start..name_start + 5], b"init\0");
        let data_start = (name_start + 5).next_multiple_of(4);
        assert_eq!(&bytes[data_start..data_start + 8], b"hello\0\0\0");
        assert!(bytes[data_start + 8..].starts_with(b"070701"), "trailer entry follows");
    }

    #[test]
    fn device_node_carries_its_numbers() {
        let mut archive = Archive::default();
        archive.character_device("dev/console", 5, 1);
        let bytes = archive.finish();
        assert_eq!(&bytes[6 + 8..6 + 16], b"000021b6", "mode: character device, 0666");
        assert_eq!(&bytes[6 + 9 * 8..6 + 11 * 8], b"0000000500000001");
    }
}
