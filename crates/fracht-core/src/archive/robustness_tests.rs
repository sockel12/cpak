//! Damaged and hostile input must come back as an error or as entries, never
//! as a panic and never after an absurd time. The plain tar, which is mostly
//! zeros, is sampled; the others are tried at every byte. The kernel jobs run
//! these under emulation with a time limit for the whole run, so they are kept small.

use std::panic::catch_unwind;
use std::time::{Duration, Instant};

use super::*;

const FIXTURES: [(&str, &[u8]); 6] = [
    ("tar", include_bytes!("../../tests/archives/good.tar")),
    ("tar.gz", include_bytes!("../../tests/archives/good.tar.gz")),
    ("tar.xz", include_bytes!("../../tests/archives/good.tar.xz")),
    ("tar.bz2", include_bytes!("../../tests/archives/good.tar.bz2")),
    ("tar.zst", include_bytes!("../../tests/archives/good.tar.zst")),
    ("zip", include_bytes!("../../tests/archives/good.zip")),
];

fn stride(format: &str) -> usize {
    if format == "tar" { 7 } else { 1 }
}

fn survives(format: &str, what: &str, bytes: &[u8]) {
    let start = Instant::now();
    let outcome = catch_unwind(|| {
        let _ = unpack_upstream(bytes);
    });
    assert!(outcome.is_ok(), "{format}: {what} panicked");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{format}: {what} took {:?}",
        start.elapsed()
    );
}

#[test]
fn no_truncation_of_any_format_panics() {
    for (format, bytes) in FIXTURES {
        for len in (0..bytes.len()).step_by(stride(format)) {
            survives(format, &format!("cut at {len}"), &bytes[..len]);
        }
    }
}

#[test]
fn no_single_byte_change_of_any_format_panics() {
    for (format, bytes) in FIXTURES {
        let mut changed = bytes.to_vec();
        for at in (0..bytes.len()).step_by(stride(format)) {
            for value in [bytes[at] ^ 0xff, 0] {
                changed[at] = value;
                survives(format, &format!("byte {at} set to {value}"), &changed);
            }
            changed[at] = bytes[at];
        }
    }
}
