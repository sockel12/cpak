//! A damaged or hostile patch must come back as an error or as a tree, never
//! as a panic and never after an absurd time. The patch is small, so that the
//! emulated kernel jobs, which have a time limit for the whole run, stay fast.

use std::panic::catch_unwind;
use std::time::{Duration, Instant};

use super::*;

const PATCH: &[u8] = b"From 1 Mon Sep 17 00:00:00 2001\nSubject: x\n---\n\
diff --git a/src/a.c b/src/a.c\nindex 1..2 100644\n--- a/src/a.c\n+++ b/src/a.c\n\
@@ -1,3 +1,3 @@ int a\n one\n-two\n+zwei\n three\n\
@@ -4 +4,2 @@\n-4\n\\ No newline at end of file\n+4\n+four\n\
diff --git \"a/q\\303\\244\" \"b/q\\303\\244\"\nnew file mode 100755\n--- /dev/null\n+++ \"b/q\\303\\244\"\n@@ -0,0 +1 @@\n+x\r\n\
diff --git a/gone b/gone\ndeleted file mode 100644\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-g\n\
diff --git a/m b/m\nold mode 100644\nnew mode 100755\n";

fn source() -> Vec<Entry> {
    [("src/a.c", &b"one\ntwo\nthree\n4"[..]), ("gone", b"g\n"), ("m", b"")]
        .into_iter()
        .map(|(path, contents)| Entry {
            path: path.to_owned(),
            contents: contents.to_vec(),
            executable: false,
        })
        .collect()
}

fn survives(what: &str, bytes: &[u8]) {
    let start = Instant::now();
    let outcome = catch_unwind(|| {
        if let Ok(patch) = Patch::parse("p.patch", bytes) {
            let _ = apply_within(source(), &[patch], 1 << 20, Limit::Pinned);
        }
    });
    assert!(outcome.is_ok(), "{what} panicked");
    assert!(start.elapsed() < Duration::from_secs(5), "{what} took {:?}", start.elapsed());
}

#[test]
fn the_patch_applies_whole() {
    let patch = Patch::parse("p.patch", PATCH).unwrap();
    let out = apply_within(source(), &[patch], 1 << 20, Limit::Pinned).unwrap();
    let paths: Vec<&str> = out.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["m", "qä", "src/a.c"]);
}

#[test]
fn no_truncation_of_a_patch_panics() {
    for len in 0..PATCH.len() {
        survives(&format!("cut at {len}"), &PATCH[..len]);
    }
}

#[test]
fn no_single_byte_change_of_a_patch_panics() {
    let mut changed = PATCH.to_vec();
    for at in 0..PATCH.len() {
        for value in [PATCH[at] ^ 0xff, 0, b'\n', b'9', b'-', b'+', b' ', b'"', b'\\', b'/'] {
            changed[at] = value;
            survives(&format!("byte {at} set to {value}"), &changed);
        }
        changed[at] = PATCH[at];
    }
}
