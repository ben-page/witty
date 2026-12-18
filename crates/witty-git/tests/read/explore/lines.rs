//! Bounded file content, line ranges and shallow history.

use super::{View, commit, fs, repo};
use witty_core::git::MAX_PATCH;
use witty_core::git::explore::{Format, MAX_BLOB, MAX_LINE, PAGE_LINES};

#[test]
fn binary_images_and_huge_blobs_stay_bounded() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("binary"), b"data\0binary").unwrap();
    fs::write(dir.join("image"), b"\x89PNG\r\n\x1a\nbytes").unwrap();
    fs::write(dir.join("long"), vec![b'x'; MAX_PATCH + 1]).unwrap();
    fs::write(dir.join("huge"), vec![b'x'; MAX_BLOB + 1]).unwrap();
    fs::write(dir.join("empty"), b"").unwrap();
    commit(&dir, "files");
    let view = View::new(&reader, &dir);
    for (path, format) in [("binary", Format::Binary), ("image", Format::Image)] {
        let page = view.content(&view.head, path.as_bytes(), true, 1, false);
        assert_eq!(page.format, format);
        assert!(page.lines.is_empty());
    }
    let empty = view.content(&view.head, b"empty", true, 1, false);
    assert!(!empty.incomplete);
    assert!(empty.lines.is_empty());
    let page = view.content(&view.head, b"long", false, 1, false);
    assert!(page.incomplete);
    assert_eq!(page.size, (MAX_PATCH + 1) as u64);
    assert_eq!(page.lines[0].text.len(), MAX_LINE);
    let huge = view.content(&view.head, b"huge", true, 1, true);
    assert!(huge.incomplete);
    assert!(huge.lines.iter().all(|l| l.origin.is_none()));
}

#[test]
fn line_windows_can_jump_expand_and_clamp_without_changing_origin_numbers() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let lines = "some text\n".repeat(2000);
    fs::write(dir.join("code"), format!("{lines}last line")).unwrap();
    fs::write(
        dir.join("bigger"),
        format!("{}\nend", "x".repeat(MAX_PATCH)),
    )
    .unwrap();
    commit(&dir, "files");
    let view = View::new(&reader, &dir);
    let first = view.content(&view.head, b"code", true, 1, false);
    assert_eq!(first.first, 1);
    assert!(first.lines.len() <= PAGE_LINES);
    let last = view.content(&view.head, b"code", true, u32::MAX, false);
    let line = last.lines.last().unwrap();
    assert_eq!(line.text, "last line");
    assert_eq!(line.origin.as_ref().unwrap().line, 2001);
    assert!(last.first > 1);
    let expanded = view.content(&view.head, b"bigger", false, 2, true);
    assert_eq!(expanded.lines[1].text, "end");
}

#[test]
fn shallow_boundary_has_no_invented_blame_parent() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("file"), "old").unwrap();
    commit(&dir, "root");
    fs::write(dir.join("file"), "edited").unwrap();
    let tip = commit(&dir, "tip");
    fs::write(dir.join(".git/shallow"), format!("{tip}\n")).unwrap();
    let view = View::new(&reader, &dir);
    let blame = view.content(&tip, b"file", true, 1, false);
    let origin = blame.lines[0].origin.as_ref().unwrap();
    assert_eq!(origin.at, tip);
    assert!(origin.previous.is_none());
}

#[test]
fn blank_lines_page_without_losing_empty_rows_or_manufacturing_a_trailing_one() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("whitespace"), b"\n".repeat(5655)).unwrap();
    let head = commit(&dir, "blank lines");
    let view = View::new(&reader, &dir);
    for page in 0..6 {
        let first = 1 + page * 1024;
        let data = view.content(&head, b"whitespace", true, first, false);
        assert_eq!(data.first, first);
        assert_eq!(data.total, 5655);
        assert!(!data.incomplete);
        assert_eq!(data.lines.len(), if page == 5 { 535 } else { 1024 });
        for (number, line) in (first..).zip(&data.lines) {
            assert!(line.text.is_empty());
            assert_eq!(line.origin.as_ref().unwrap().line, number);
        }
    }
}
