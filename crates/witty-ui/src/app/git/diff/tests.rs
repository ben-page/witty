//! Preview indexing, line numbers, split pairing and search boundaries.

use super::*;

#[test]
fn only_hunks_have_line_numbers_and_removed_lines_do_not_advance_new_numbers() {
    let p = Patch::new(
        "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -6,2 +5,2 @@ f\n a\n---removed\n+++added\n"
            .into(),
        false,
    );
    assert_eq!(p.rows[1].kind, Kind::Text);
    assert_eq!((p.rows[4].left, p.rows[4].right), (Some(6), Some(5)));
    assert_eq!((p.rows[5].left, p.rows[5].right), (Some(7), None));
    assert_eq!((p.rows[6].left, p.rows[6].right), (None, Some(6)));
    assert_eq!(p.rows[6].kind, Kind::Added);
}

#[test]
fn split_pairs_matching_edits_and_keeps_the_following_context_in_sync() {
    let p = Patch::new("@@ -6,3 +5,4 @@\n-let first = 1;\n-let second = 2;\n+// heading\n+let first = 3;\n+let second = 4;\n end\n".into(), false);
    assert_eq!(
        p.split,
        [
            Pair::Wide(0),
            Pair::Sides(None, Some(3)),
            Pair::Sides(Some(1), Some(4)),
            Pair::Sides(Some(2), Some(5)),
            Pair::Sides(Some(6), Some(6)),
        ]
    );
    assert_eq!(p.rows[1].target, Some(6));
    assert_eq!(p.rows[2].target, Some(7));
    assert_eq!(p.rows[6].target, Some(8));
    assert_eq!(p.rows[3].split, 1);
    assert_eq!(p.rows[6].split, 4);
}

#[test]
fn no_newline_markers_follow_the_correct_side_of_an_edit() {
    let p = Patch::new("@@ -1 +1 @@\n-before\n\\ No newline at end of file\n+after\n\\ No newline at end of file\n".into(), false);
    assert_eq!(
        p.split,
        [
            Pair::Wide(0),
            Pair::Sides(Some(1), Some(3)),
            Pair::Sides(Some(2), Some(4)),
        ]
    );
    assert_eq!(p.rows[2].target, None);
    assert_eq!(p.rows[3].right, Some(1));
}

#[test]
fn deletion_targets_stay_on_the_remaining_side_and_counts_end_hunks() {
    let p = Patch::new("@@ -3,2 +3 @@\n keep\n-last\n--- a/next\n+++ b/next\n@@ -1,2 +0,0 @@\n-gone\n-also gone\n@@ -7 +6,0 @@\n-later\n".into(), false);
    assert_eq!(p.hunks, [0, 5, 8]);
    assert_eq!(p.rows[2].target, Some(3));
    assert!(
        p.rows[3..=4]
            .iter()
            .all(|l| l.left.is_none() && l.right.is_none())
    );
    assert_eq!(p.rows[6].target, Some(1));
    assert_eq!(p.rows[9].target, Some(6));
}

#[test]
fn combined_conflict_prefixes_are_wide_with_result_line_numbers() {
    let p = Patch::new("diff --cc file\n@@@ -2,3 -6,3 +8,4 @@@\n  before\n- old left\n -old right\n++resolved one\n++resolved two\n  after\n".into(), false);
    assert!(p.combined);
    assert!(p.split.iter().all(|pair| matches!(pair, Pair::Wide(_))));
    assert_eq!(p.rows[2].right, Some(8));
    assert_eq!(p.rows[3].right, None);
    assert_eq!(p.rows[4].right, None);
    assert_eq!(p.rows[5].right, Some(9));
    assert_eq!(p.rows[7].right, Some(11));
}

#[test]
fn repeated_substrings_and_unicode_edits_keep_valid_disjoint_intraline_spans() {
    let p = Patch::new(
        "@@ -1 +1 @@\n-α 😃 élève 終\n+α 😀 élève 文\n".into(),
        false,
    );
    let ranges: Vec<_> = p.changes.iter().map(|r| &p.text[r.clone()]).collect();
    assert_eq!(ranges, ["😃", "終", "😀", "文"]);
}

#[test]
fn path_headers_pick_syntax_per_file_including_a_deletion() {
    let p = Patch::new("diff --git a/a.py b/a.py\n--- a/a.py\n+++ /dev/null\n@@ -1 +0,0 @@\n-return 42 # present\ndiff --git a/b.txt b/b.txt\n@@ -0,0 +1 @@\n+return 42 # plain\n".into(), false);
    let words: Vec<_> = p.tokens.iter().map(|t| &p.text[t.span.clone()]).collect();
    assert_eq!(words, ["return", "42", "# present"]);
}

#[test]
fn long_unicode_rows_can_be_windowed_at_either_end_without_cutting_text() {
    let raw = format!("@@ -0,0 +1 @@\n+{}suffix\n", "🙂文".repeat(50_000));
    let p = Patch::new(raw.clone(), false);
    assert_eq!(p.original, raw);
    assert!(!p.truncated && !p.capped);
    let row = &p.rows[1];
    let end = p.column(row, row.span.end);
    let (slice, first) = p.window(row, end - 80, end);
    assert!(first <= end - 80 && first + 256 > end);
    assert!(slice.len() < 1_024);
    assert!(p.text[slice].ends_with("suffix"));
    let (start, _) = p.window(row, 0, 80);
    assert!(p.text[start].starts_with("+🙂文"));
}

#[test]
fn line_limit_bounds_even_newline_only_input_without_losing_copy_data() {
    let p = Patch::new("\n".repeat(MAX_ROWS + 2), false);
    assert!(p.capped);
    assert_eq!(p.rows.len(), MAX_ROWS);
    assert_eq!(p.split.len(), MAX_ROWS);
    assert_eq!(p.original.len(), MAX_ROWS + 2);
}

#[test]
fn search_crosses_a_utf8_batch_boundary_without_dropping_or_repeating_a_hit() {
    let mut find = Find::default();
    find.query = "éx".into();
    let text = format!("{}éxéx", "z".repeat(find::BATCH - 1));
    while find.scanned < text.len() {
        find.scan(&text);
    }
    assert_eq!(find.hits, [find::BATCH - 1, find::BATCH + 2]);
}

#[test]
fn only_mode_headers_get_file_type_annotations() {
    let p = Patch::new(
        "commit abc\nMerge: aaa bbb\n    change mode 120000\n\ndiff --git a/old b/new\nrename from path mode 160000\nrename to new\nold mode 100644\nnew mode 100755\nindex aaa..bbb 160000\n".into(),
        false,
    );
    let line = |i: usize| &p.text[p.rows[i].span.clone()];
    assert!(line(1).contains("First parent"));
    assert_eq!(line(2), "    change mode 120000");
    assert_eq!(line(5), "rename from path mode 160000");
    assert_eq!(line(6), "rename to new");
    assert!(line(7).contains("Regular file"));
    assert!(line(8).contains("Executable"));
    assert!(line(9).contains("Submodule"));
}

#[test]
fn an_unpaired_removed_line_after_a_replacement_points_to_the_next_remaining_line() {
    let p = Patch::new(
        "@@ -10,3 +7,2 @@\n-let old_value = 10;\n-gone\n+let new_value = 11;\n next\n".into(),
        false,
    );
    assert_eq!(p.rows[1].target, Some(7));
    assert_eq!(p.rows[2].target, Some(8));
    assert_eq!(p.rows[4].target, Some(8));
}

#[test]
fn letters_shared_by_unrelated_words_do_not_fragment_an_edit() {
    let p = Patch::new(
        "@@ -1 +1 @@\n-let state = \"pending\";\n+let state = \"ready\";\n".into(),
        false,
    );
    let changes: Vec<_> = p.changes.iter().map(|r| &p.text[r.clone()]).collect();
    assert_eq!(changes, ["pending", "ready"]);
}

#[test]
fn removal_at_the_end_of_a_replacement_uses_the_last_result_line() {
    let p = Patch::new(
        "@@ -10,3 +7,2 @@\n-one = 1\n-two = 2\n-gone\n+one = 3\n+two = 4\n".into(),
        false,
    );
    assert_eq!(p.rows[3].target, Some(8));
}
