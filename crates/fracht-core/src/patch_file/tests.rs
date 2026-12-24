use super::*;

fn entry(path: &str, contents: &[u8]) -> Entry {
    Entry { path: path.to_owned(), contents: contents.to_vec(), executable: false }
}

fn tree(files: &[(&str, &str)]) -> Vec<Entry> {
    files.iter().map(|(path, contents)| entry(path, contents.as_bytes())).collect()
}

fn applied(files: &[(&str, &str)], patches: &[&str]) -> Result<Vec<Entry>, PatchError> {
    let parsed: Vec<Patch> = patches
        .iter()
        .enumerate()
        .map(|(at, text)| Patch::parse(&format!("p{at}.patch"), text.as_bytes()))
        .collect::<Result<_, _>>()?;
    apply(tree(files), &parsed, Limit::Pinned)
}

fn contents_of(entries: &[Entry], path: &str) -> Option<String> {
    let found = entries.iter().find(|entry| entry.path == path)?;
    Some(String::from_utf8_lossy(&found.contents).into_owned())
}

fn error(files: &[(&str, &str)], patches: &[&str]) -> String {
    applied(files, patches).unwrap_err().to_string()
}

const TEN: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";

#[test]
fn a_hunk_at_line_1_changes_the_first_line() {
    let patch = "--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-1\n+one\n 2\n";
    let out = applied(&[("f", TEN)], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "f").unwrap(), TEN.replacen("1\n", "one\n", 1));
}

#[test]
fn a_hunk_at_the_end_appends() {
    let patch = "--- a/f\n+++ b/f\n@@ -9,2 +9,3 @@\n 9\n 10\n+11\n";
    let out = applied(&[("f", TEN)], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "f").unwrap(), format!("{TEN}11\n"));
}

#[test]
fn later_hunks_apply_at_the_lines_of_the_original_file() {
    let patch = "diff --git a/f b/f\nindex 1234567..89abcde 100644\n--- a/f\n+++ b/f\n\
                 @@ -1,2 +1,4 @@\n 1\n+1a\n+1b\n 2\n\
                 @@ -5,3 +7,2 @@\n 5\n-6\n 7\n\
                 @@ -10 +11 @@\n-10\n+ten\n";
    let out = applied(&[("f", TEN)], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "f").unwrap(), "1\n1a\n1b\n2\n3\n4\n5\n7\n8\n9\nten\n");
}

#[test]
fn an_insertion_with_count_0_goes_after_the_line_it_names() {
    let patch = "--- a/f\n+++ b/f\n@@ -0,0 +1 @@\n+zero\n@@ -3,0 +5 @@\n+3a\n";
    let out = applied(&[("f", "1\n2\n3\n4\n")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "f").unwrap(), "zero\n1\n2\n3\n3a\n4\n");
}

#[test]
fn files_are_created_and_deleted() {
    let patch = "diff --git a/new.h b/new.h\nnew file mode 100755\nindex 0000000..1111111\n\
                 --- /dev/null\n+++ b/new.h\n@@ -0,0 +1,2 @@\n+#pragma once\n+int n;\n\
                 diff --git a/old.c b/old.c\ndeleted file mode 100644\nindex 2222222..0000000\n\
                 --- a/old.c\n+++ /dev/null\n@@ -1 +0,0 @@\n-int old;\n";
    let out = applied(&[("old.c", "int old;\n"), ("keep.c", "")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "new.h").unwrap(), "#pragma once\nint n;\n");
    assert!(out.iter().find(|entry| entry.path == "new.h").unwrap().executable);
    assert_eq!(contents_of(&out, "old.c"), None);
    let paths: Vec<&str> = out.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["keep.c", "new.h"], "sorted");
}

#[test]
fn empty_files_are_created_and_deleted_without_hunks() {
    let patch = "diff --git a/empty b/empty\nnew file mode 100644\nindex 0000000..e69de29\n\
                 diff --git a/gone b/gone\ndeleted file mode 100644\nindex e69de29..0000000\n";
    let out = applied(&[("gone", "")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "empty").unwrap(), "");
    assert_eq!(contents_of(&out, "gone"), None);
    let text = error(&[("gone", "x\n")], &[patch]);
    assert!(text.starts_with("patch `p0.patch` deletes `gone`, but the file has lines"), "{text}");
}

#[test]
fn a_mode_change_alone_sets_the_executable_bit() {
    let patch = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
    let out = applied(&[("run.sh", "echo\n")], &[patch]).unwrap();
    assert!(out[0].executable);
    assert_eq!(contents_of(&out, "run.sh").unwrap(), "echo\n");
}

#[test]
fn no_newline_at_end_of_file_is_honored_on_both_sides() {
    let adds = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+a\n";
    assert_eq!(contents_of(&applied(&[("f", "a")], &[adds]).unwrap(), "f").unwrap(), "a\n");
    let drops = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+a\n\\ No newline at end of file\n";
    assert_eq!(contents_of(&applied(&[("f", "a\n")], &[drops]).unwrap(), "f").unwrap(), "a");
    let text = error(&[("f", "a\n")], &[adds]);
    assert!(text.contains("expected: \"a\"\n  found:    \"a\\n\""), "{text}");
}

#[test]
fn crlf_content_is_kept_byte_for_byte() {
    let patch = "--- a/w.c\n+++ b/w.c\n@@ -1,2 +1,2 @@\n x\r\n-y\r\n+z\r\n";
    let out = applied(&[("w.c", "x\r\ny\r\n")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "w.c").unwrap(), "x\r\nz\r\n");
    let text = error(&[("w.c", "x\ny\n")], &[patch]);
    assert!(text.contains("expected: \"x\\r\\n\"\n  found:    \"x\\n\""), "{text}");
}

#[test]
fn patches_apply_in_order_and_see_what_the_earlier_ones_did() {
    let first = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n";
    let second = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-b\n+c\n";
    let out = applied(&[("f", "a\n")], &[first, second]).unwrap();
    assert_eq!(contents_of(&out, "f").unwrap(), "c\n");
    let text = error(&[("f", "a\n")], &[second, first]);
    assert!(text.starts_with("patch `p0.patch` does not apply to `f`"), "{text}");
}

#[test]
fn a_mail_header_before_the_first_file_is_skipped() {
    let patch = "From 0123 Mon Sep 17 00:00:00 2001\nFrom: A <a@example.com>\nSubject: [PATCH] fix\n\n\
                 ---\n f | 2 +-\n 1 file changed\n\n\
                 diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1 +1 @@ int main()\n-a\n+b\n\
                 -- \n2.43.0\n\n";
    let out = applied(&[("f", "a\n")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "f").unwrap(), "b\n");
}

#[test]
fn diff_u_output_with_times_after_the_names_is_read() {
    let patch = "--- a/src/f.c\t2024-01-01 10:00:00.000000000 +0100\n\
                 +++ b/src/f.c\t2024-01-02 10:00:00.000000000 +0100\n@@ -1 +1 @@\n-a\n+b\n";
    let out = applied(&[("src/f.c", "a\n")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "src/f.c").unwrap(), "b\n");
}

#[test]
fn quoted_names_are_unquoted() {
    let patch = "diff --git \"a/sp ace\\303\\244\" \"b/sp ace\\303\\244\"\n\
                 --- \"a/sp ace\\303\\244\"\n+++ \"b/sp ace\\303\\244\"\n@@ -1 +1 @@\n-a\n+b\n";
    let out = applied(&[("sp aceä", "a\n")], &[patch]).unwrap();
    assert_eq!(contents_of(&out, "sp aceä").unwrap(), "b\n");
}

#[test]
fn a_hunk_that_does_not_apply_names_the_patch_file_hunk_and_line() {
    let patch =
        "--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n 1\n-2\n+two\n@@ -6,3 +6,3 @@\n 6\n-7\n+seven\n 8\n";
    let changed = TEN.replace("7\n", "SEVEN\n");
    assert_eq!(
        error(&[("f", &changed)], &[patch]),
        "patch `p0.patch` does not apply to `f`: hunk 2, `@@ -6,3 +6,3 @@`, differs at line 7\n  \
         expected: \"7\\n\"\n  \
         found:    \"SEVEN\\n\"\n  \
         fracht applies a hunk only at the line it names, with every context line and every removed \
         line as the patch has them; make the patch against the code that [source] names, \
         with the patches before it applied"
    );
}

#[test]
fn a_hunk_is_not_searched_for_elsewhere() {
    let shifted = format!("0\n{TEN}");
    let patch = "--- a/f\n+++ b/f\n@@ -3 +3 @@\n-3\n+three\n";
    let text = error(&[("f", &shifted)], &[patch]);
    assert!(
        text.contains("differs at line 3\n  expected: \"3\\n\"\n  found:    \"2\\n\""),
        "{text}"
    );
    let short = error(&[("f", "1\n2\n")], &[patch]);
    assert!(short.contains("found:    the end of the file"), "{short}");
    let past = "--- a/f\n+++ b/f\n@@ -5,0 +6 @@\n+x\n";
    assert_eq!(
        error(&[("f", "1\n2\n")], &[past]).lines().next().unwrap(),
        "patch `p0.patch` does not apply to `f`: hunk 1, `@@ -5,0 +6 @@`, starts after the end of the file, which has 2 lines"
    );
}

#[test]
fn hunks_out_of_order_are_refused() {
    let patch = "--- a/f\n+++ b/f\n@@ -5 +5 @@\n-5\n+five\n@@ -2 +2 @@\n-2\n+two\n";
    let text = error(&[("f", TEN)], &[patch]);
    assert!(
        text.starts_with(
            "patch `p0.patch` does not apply to `f`: hunk 2, `@@ -2 +2 @@`, starts before"
        ),
        "{text}"
    );
}

#[test]
fn missing_and_existing_files_are_errors() {
    let modify = "--- a/missing.c\n+++ b/missing.c\n@@ -1 +1 @@\n-a\n+b\n";
    assert!(
        error(&[], &[modify])
            .starts_with("patch `p0.patch` changes `missing.c`, which the source does not have\n")
    );
    let create = "--- /dev/null\n+++ b/f\n@@ -0,0 +1 @@\n+a\n";
    assert!(
        error(&[("f", "")], &[create])
            .starts_with("patch `p0.patch` creates `f`, which the source has already\n")
    );
    let below = "--- /dev/null\n+++ b/f/g\n@@ -0,0 +1 @@\n+a\n";
    assert!(
        error(&[("f", "")], &[below]).contains("creates `f/g`, but the source has the file `f`")
    );
    let over = "--- /dev/null\n+++ b/d\n@@ -0,0 +1 @@\n+a\n";
    assert!(
        error(&[("d/x", "")], &[over])
            .contains("creates `d`, but the source has files below it, such as `d/x`")
    );
    let case = "--- /dev/null\n+++ b/README\n@@ -0,0 +1 @@\n+a\n";
    let text = error(&[("readme", "")], &[case]);
    assert!(
        text.starts_with("after patch `p0.patch`, the source has both `README` and `readme`"),
        "{text}"
    );
}

#[test]
fn names_that_leave_the_source_are_refused() {
    for (name, why) in [
        ("a/../etc/passwd", "holds `.` or `..`"),
        ("a/./f", "holds `.` or `..`"),
        ("/etc/passwd", "is absolute"),
        ("a/x//y", "has an empty part"),
        ("a/x\\\\y", "holds a backslash"),
        ("\"a/x\\000y\"", "holds a NUL"),
        ("a/", "names nothing once its first part is stripped"),
    ] {
        for patch in [
            format!("--- {name}\n+++ {name}\n@@ -1 +1 @@\n-a\n+b\n"),
            format!("--- /dev/null\n+++ {name}\n@@ -0,0 +1 @@\n+b\n"),
        ] {
            let text = error(&[("f", "a\n")], &[&patch]);
            assert!(text.starts_with("patch `p0.patch`, line "), "{name}: {text}");
            assert!(text.contains(why), "{name}: {text}");
        }
    }
    let flat = error(&[("f", "a\n")], &["--- f\n+++ f\n@@ -1 +1 @@\n-a\n+b\n"]);
    assert!(flat.contains("the file name `f` has no leading part to strip"), "{flat}");
}

#[test]
fn renames_copies_binaries_links_and_submodules_are_refused() {
    for (header, what) in [
        ("similarity index 100%\nrename from x\nrename to y\n", "renames or copies a file"),
        ("copy from x\ncopy to y\n", "renames or copies a file"),
        ("index 1..2\nGIT binary patch\nliteral 0\n", "changes a binary file"),
        ("index 1..2\nBinary files a/x and b/x differ\n", "changes a binary file"),
        ("new file mode 120000\n", "creates or changes a symbolic link"),
        ("new file mode 160000\n", "changes a git submodule"),
    ] {
        let patch = format!("diff --git a/x b/x\n{header}");
        let text = error(&[("x", "")], &[&patch]);
        assert!(text.contains(&format!("{what}, which fracht does not apply")), "{text}");
    }
    let renamed = error(&[("x", "a\n")], &["--- a/x\n+++ b/y\n@@ -1 +1 @@\n-a\n+b\n"]);
    assert_eq!(
        renamed,
        "patch `p0.patch`, line 2: the patch renames or copies a file, which fracht does not apply\n  \
         make the patch with `git diff --no-renames`, which writes a rename as a deletion and a creation"
    );
}

#[test]
fn malformed_patches_are_errors_with_their_line() {
    for (patch, line, problem) in [
        ("--- a/f\n+++ b/f\n@@ -1 +1\n-a\n", 3, "the hunk header is not of the form"),
        ("--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-a\n", 5, "the patch ends before"),
        ("--- a/f\n+++ b/f\n@@ -1 +1 @@\n*a\n", 4, "does not start with a space"),
        ("--- a/f\n+++ b/f\n@@ -1 +1 @@\n\\ No newline\n", 4, "follows no line"),
        ("--- a/f\n+++ b/f\n@@ -4294967296999999999999 +1 @@\n-a\n", 3, "hunk header"),
        ("--- a/f\n+++ b/f\n@@ -0,1 +1 @@\n-a\n", 3, "hunk header"),
        ("--- a/f\n+++ b/f\nfoo\n", 3, "not followed by a hunk"),
        (
            "--- /dev/null\n+++ /dev/null\n@@ -0,0 +0,0 @@\n",
            2,
            "both `---` and `+++` name /dev/null",
        ),
        ("diff --git a/f b/f\nnew file mode 10x644\n", 2, "`10x644` is not a file mode"),
        ("diff --git a/f b/g\nnew mode 100755\n", 1, "cannot be read from the `diff --git` line"),
        ("diff --git a/f b/f\nindex 1..2\n", 3, "changes neither the content nor the mode"),
        ("--- \"a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n", 1, "quoted file name"),
    ] {
        let text = error(&[("f", "a\n")], &[patch]);
        let start = format!("patch `p0.patch`, line {line}: ");
        assert!(text.starts_with(&start) && text.contains(problem), "{patch:?}: {text}");
    }
    assert!(error(&[], &["just text\n"]).starts_with("patch `p0.patch` changes no file"));
}

#[test]
fn hostile_line_numbers_do_not_overflow() {
    for header in [
        "@@ -4294967295,1 +1 @@",
        "@@ -18446744073709551615 +1 @@",
        "@@ -18446744073709551615,0 +1 @@",
    ] {
        let patch = format!("--- a/f\n+++ b/f\n{header}\n-a\n+b\n");
        let patch = if header.ends_with(",0 +1 @@") { patch.replace("-a\n", "") } else { patch };
        let text = error(&[("f", "a\n")], &[&patch]);
        assert!(text.contains("does not apply") || text.contains("line 3"), "{header}: {text}");
    }
}

#[test]
fn the_tree_may_not_grow_past_its_limit() {
    let patch =
        Patch::parse("big.patch", b"--- a/f\n+++ b/f\n@@ -1 +1,2 @@\n a\n+bbbbbbbb\n").unwrap();
    let text = apply_within(tree(&[("f", "a\n")]), std::slice::from_ref(&patch), 8, Limit::Pinned)
        .unwrap_err()
        .to_string();
    assert!(text.starts_with("after patch `big.patch`, the source is larger than "), "{text}");
    assert!(apply_within(tree(&[("f", "a\n")]), &[patch], 11, Limit::Pinned).is_ok());
}

#[test]
fn too_many_hunks_or_patches_are_refused() {
    let mut text = String::from("--- a/f\n+++ b/f\n");
    for _ in 0..=MAX_HUNKS {
        text.push_str("@@ -0,0 +1 @@\n+x\n");
    }
    let refused = Patch::parse("many.patch", text.as_bytes()).unwrap_err().to_string();
    assert!(refused.starts_with("patch `many.patch` has more than 100000 hunks"), "{refused}");
    assert!(check_count(MAX_PATCHES).is_ok());
    assert!(check_count(MAX_PATCHES + 1).unwrap_err().to_string().contains("1001 patches"));
}

#[test]
fn without_patches_the_tree_is_unchanged() {
    let files = tree(&[("b", "1"), ("a", "2")]);
    assert_eq!(apply(files.clone(), &[], Limit::Pinned).unwrap(), files);
}

#[test]
fn the_tree_name_depends_on_every_patch_and_their_order() {
    let archive = Sha256::of(b"archive");
    let (one, two) = (Sha256::of(b"one"), Sha256::of(b"two"));
    let plain = tree_name(&archive, None, &[]);
    assert_eq!(plain, archive.to_string(), "unpatched code keeps its name");
    let prefixed = tree_name(&archive, Some("tiny-1.0"), &[]);
    assert_eq!(prefixed, format!("{archive}-{}", key("tiny-1.0")));
    let names = [
        tree_name(&archive, None, std::slice::from_ref(&one)),
        tree_name(&archive, None, std::slice::from_ref(&two)),
        tree_name(&archive, None, &[one.clone(), two.clone()]),
        tree_name(&archive, None, &[two.clone(), one.clone()]),
        tree_name(&archive, Some("tiny-1.0"), std::slice::from_ref(&one)),
    ];
    let distinct: std::collections::BTreeSet<&String> = names.iter().collect();
    assert_eq!(distinct.len(), names.len(), "{names:?}");
    assert!(
        names.iter().all(|name| name.starts_with(archive.as_str()) && name.contains("-patched-"))
    );
    assert_eq!(names[0], tree_name(&archive, None, &[one]), "the same patches give the same name");
}
