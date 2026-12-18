use super::*;

const FULL: &[u8] = b"diff --git a/file b/file\nindex 123..789 100644\n--- a/file\n+++ b/file\n@@ -1,5 +1,5 @@\n-one\r\n+1\r\n two\r\n-three\r\n+3\r\n four\r\n-five\n\\ No newline at end of file\n+5\n\\ No newline at end of file\n";
const VIEW: &str = "diff --git a/file b/file\nindex 123..789 100644\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-one\r\n+1\r\n@@ -3 +3 @@\n-three\r\n+3\r\n@@ -5 +5 @@\n-five\n\\ No newline at end of file\n+5\n\\ No newline at end of file\n";

#[test]
fn sparse_display_maps_selected_rows_to_full_context_and_preserves_eof() {
    let pick = build(
        b"file",
        VIEW,
        FULL,
        &Selection::Lines(vec![5, 6, 11, 13]),
        false,
    )
    .unwrap();
    assert_eq!(pick.count, 4);
    assert!(pick.bytes.ends_with(b"@@ -1,5 +1,5 @@\n-one\r\n+1\r\n two\r\n three\r\n four\r\n-five\n\\ No newline at end of file\n+5\n\\ No newline at end of file\n"));
}

#[test]
fn reverse_uses_postimage_context_and_a_single_display_hunk() {
    let pick = build(b"file", VIEW, FULL, &Selection::Hunk(7), true).unwrap();
    assert_eq!(pick.count, 2);
    assert!(pick.bytes.ends_with(b"@@ -1,5 +1,5 @@\n 1\r\n two\r\n-three\r\n+3\r\n four\r\n 5\n\\ No newline at end of file\n"));
}

#[test]
fn ignore_space_does_not_include_hidden_rows() {
    let shown = "@@ -3 +3 @@\n-three\r\n+3\r\n";
    let pick = build(b"file", shown, FULL, &Selection::Hunk(0), false).unwrap();
    assert!(pick.bytes.ends_with(b"@@ -1,5 +1,5 @@\n one\r\n two\r\n-three\r\n+3\r\n four\r\n five\n\\ No newline at end of file\n"));
}

#[test]
fn invalid_mixed_or_missing_rows_do_not_fall_back_to_file() {
    for rows in [
        vec![],
        vec![1],
        vec![5, 5],
        vec![6, 5],
        vec![5, 7],
        vec![12],
        vec![51],
        vec![13],
    ] {
        assert!(
            build(b"file", VIEW, FULL, &Selection::Lines(rows.clone()), false).is_err(),
            "{rows:?}"
        );
    }
    assert!(build(b"file", VIEW, FULL, &Selection::Hunk(6), false).is_err());
    assert!(
        build(
            b"file",
            &VIEW.replace("three", "stale"),
            FULL,
            &Selection::Hunk(7),
            false
        )
        .is_err()
    );
    assert!(
        build(
            b"file",
            VIEW,
            &FULL[..FULL.len() - 1],
            &Selection::Hunk(7),
            false
        )
        .is_err()
    );
    assert!(
        build(
            b"file",
            VIEW,
            b"Binary files a/file and b/file differ\n",
            &Selection::Hunk(7),
            false
        )
        .is_err()
    );
}

#[test]
fn retain_original_bytes_for_non_utf8_names_and_content() {
    let full = b"@@ -1 +1 @@\n-\xFF\n+\xFE\n";
    let pick = build(
        b"-\n\xff",
        &String::from_utf8_lossy(full),
        full,
        &Selection::Hunk(0),
        false,
    )
    .unwrap();
    assert!(
        pick.bytes
            .starts_with(b"diff --git \"a/\\055\\012\\377\" \"b/\\055\\012\\377\"\n")
    );
    assert!(pick.bytes.ends_with(b"@@ -1,1 +1,1 @@\n-\xFF\n+\xFE\n"));
}

#[test]
fn keep_new_and_deleted_modes_only_when_crossing_absence() {
    let new = "new file mode 100755\n@@ -0,0 +1,2 @@\n+a\n+b\n";
    let gone = "deleted file mode 100755\n@@ -1,2 +0,0 @@\n-a\n-b\n";
    for (text, reverse, mode) in [
        (new, false, "new file mode"),
        (gone, true, "deleted file mode"),
    ] {
        let result = build(
            b"path",
            text,
            text.as_bytes(),
            &Selection::Lines(vec![2]),
            reverse,
        )
        .unwrap();
        assert!(String::from_utf8(result.bytes).unwrap().contains(mode));
        let result = build(
            b"path",
            text,
            text.as_bytes(),
            &Selection::Lines(vec![2]),
            !reverse,
        )
        .unwrap();
        assert!(!String::from_utf8(result.bytes).unwrap().contains(mode));
    }
}

#[test]
fn reject_a_second_patch_even_when_the_first_has_no_hunks() {
    let full = b"diff --git a/old b/old\nold mode 100644\nnew mode 100755\ndiff --git a/file b/file\n@@ -1 +1 @@\n-a\n+b\n";
    assert!(
        build(
            b"file",
            &String::from_utf8_lossy(full),
            full,
            &Selection::Hunk(4),
            false
        )
        .is_err()
    );
}
