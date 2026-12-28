use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use super::*;

fn facts_of(name: &str, bytes: &[u8]) -> Option<FileFacts> {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).expect("write");
    LocalFiles.facts(&path).expect("facts")
}

fn kind_of(name: &str, bytes: &[u8]) -> FileKind {
    facts_of(name, bytes).expect("a file").kind
}

fn png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    b.extend_from_slice(&[
        0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0,
    ]);
    b
}

#[test]
fn a_text_file_is_text() {
    let facts = facts_of("a.txt", b"hello \xc3\xa9\n").expect("a file");
    assert_eq!(
        facts,
        FileFacts {
            kind: FileKind::Text,
            mime: Some("text/plain".into())
        }
    );
    assert_eq!(kind_of("empty", b""), FileKind::Text);
}

#[test]
fn a_text_file_cut_mid_character_is_text() {
    let mut bytes = vec![b'a'; 8191];
    bytes.extend_from_slice("é".as_bytes()); // 8192 bytes read cut the two-byte char
    bytes.extend_from_slice(b"more");
    assert_eq!(kind_of("cut.txt", &bytes), FileKind::Text);
}

#[test]
fn invalid_utf8_or_a_nul_is_not_text() {
    assert_eq!(kind_of("bad", b"ab\xffcd"), FileKind::Other);
    assert_eq!(kind_of("nul", b"ab\0cd"), FileKind::Other);
}

#[test]
fn a_png_is_an_image() {
    let facts = facts_of("a.png", &png()).expect("a file");
    assert_eq!(
        facts,
        FileFacts {
            kind: FileKind::Image,
            mime: Some("image/png".into())
        }
    );
}

#[test]
fn a_png_named_txt_is_still_an_image() {
    assert_eq!(kind_of("a.txt", &png()), FileKind::Image);
}

#[test]
fn an_mp3_is_audio() {
    assert_eq!(
        kind_of(
            "a.mp3",
            b"ID3\x04\x00\x00\x00\x00\x00\x0aTIT2\x00\x00\x00\x02\x00\x00\x00A\xff\xfb\x90\x00"
        ),
        FileKind::Audio
    );
}

#[test]
fn an_mp4_is_video() {
    let mut b = vec![0, 0, 0, 0x18];
    b.extend_from_slice(b"ftypmp42\0\0\0\0mp42isom");
    assert_eq!(kind_of("a.mp4", &b), FileKind::Video);
}

#[test]
fn a_folder_is_a_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let facts = LocalFiles
        .facts(dir.path())
        .expect("facts")
        .expect("a folder");
    assert_eq!(
        facts,
        FileFacts {
            kind: FileKind::Folder,
            mime: Some("inode/directory".into())
        }
    );
}

#[test]
fn a_missing_file_is_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        LocalFiles.facts(&dir.path().join("nope")).expect("facts"),
        None
    );
}

#[test]
fn a_symlinked_file_is_a_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("t.txt");
    std::fs::write(&target, "x").expect("write");
    let link = dir.path().join("l");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    assert_eq!(
        LocalFiles
            .facts(&link)
            .expect("facts")
            .expect("a file")
            .kind,
        FileKind::Text
    );
}

/// How long `facts` may take before it counts as stuck. A blocking open never returns, so any bound catches it; this
/// one is long enough that a loaded machine does not trip it.
const STUCK: Duration = Duration::from_secs(10);

/// Runs `facts` on a thread, failing instead of hanging when it blocks.
fn facts_or_stuck(path: PathBuf) -> Option<FileFacts> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(LocalFiles.facts(&path));
    });
    rx.recv_timeout(STUCK)
        .expect("facts blocked")
        .expect("facts")
}

#[test]
fn a_fifo_is_not_a_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("mkfifo");
    assert_eq!(facts_or_stuck(fifo), None);
}

#[test]
fn dev_zero_is_not_a_file() {
    assert_eq!(facts_or_stuck(PathBuf::from("/dev/zero")), None);
}

#[test]
fn a_script_is_never_media() {
    assert_eq!(kind_of("run.sh", b"#!/bin/sh\necho hi\n"), FileKind::Text);
    // Even with media magic after the shebang line's first bytes, `#!` wins.
    let mut b = b"#!".to_vec();
    b.extend_from_slice(&png());
    assert_eq!(kind_of("x.png", &b), FileKind::Other);
}

#[test]
fn an_elf_is_other() {
    let mut b = b"\x7fELF\x02\x01\x01\0".to_vec();
    b.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0x3e, 0]);
    assert_eq!(kind_of("prog", &b), FileKind::Other);
}

#[test]
fn a_desktop_file_is_text_not_media() {
    let facts = facts_of(
        "app.desktop",
        b"[Desktop Entry]\nType=Application\nExec=app\n",
    )
    .expect("a file");
    assert_eq!(facts.kind, FileKind::Text);
}

#[test]
fn a_short_file_ending_in_a_lone_lead_byte_is_not_text() {
    assert_eq!(kind_of("short", b"ab\xc3"), FileKind::Other);
}

#[test]
fn a_full_sniff_cut_mid_character_is_text() {
    let mut bytes = vec![b'a'; 8191];
    bytes.push(0xc3); // the 8192-byte read ends on a lead byte
    bytes.extend_from_slice(b"\xa9 and more");
    assert_eq!(kind_of("cut", &bytes), FileKind::Text);
}

#[test]
fn text_that_looks_like_a_weak_magic_number_is_text() {
    assert_eq!(kind_of("a", b"BMW is a car\n"), FileKind::Text);
    assert_eq!(kind_of("b", b"ID3 notes\n"), FileKind::Text);
}

#[test]
fn a_path_through_a_file_is_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("f");
    std::fs::write(&file, "x").expect("write");
    assert_eq!(LocalFiles.facts(&file.join("child")).expect("facts"), None);
}

#[test]
fn the_head_has_the_mode_and_first_bytes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("run.sh");
    let mut bytes = b"#!/bin/sh\n".to_vec();
    bytes.resize(20_000, b'x');
    std::fs::write(&path, &bytes).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751)).expect("chmod");
    let head = LocalFiles.head(&path).expect("head").expect("a file");
    assert_eq!(head.mode & 0o777, 0o751);
    assert_eq!(head.head.len(), 8192, "as much as a sniff reads");
    assert!(head.head.starts_with(b"#!/bin/sh"));
}

#[test]
fn a_missing_file_a_folder_or_a_fifo_has_no_head() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        LocalFiles.head(&dir.path().join("gone")).expect("head"),
        None
    );
    assert_eq!(LocalFiles.head(dir.path()).expect("head"), None);
    let fifo = dir.path().join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("mkfifo");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(LocalFiles.head(&fifo).map(|h| h.is_none()));
    });
    let none = rx.recv_timeout(STUCK).expect("head blocked").expect("head");
    assert!(none, "a FIFO has no head");
}

#[test]
fn preview_reads_and_rechecks_the_same_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let mut cache = crate::PreviewCache::default();
    std::fs::write(&path, png()).unwrap();
    let first = LocalFiles.preview(&path, &mut cache).unwrap().unwrap();
    assert_eq!(first.facts.kind, FileKind::Image);
    assert_eq!(first.bytes, png().len() as u64);
    assert!(first.modified.is_some());
    assert!(first.thumbnail.is_none());
    let again = LocalFiles.preview(&path, &mut cache).unwrap().unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    let other = dir.path().join("new");
    std::fs::write(&other, png()).unwrap();
    std::fs::rename(other, &path).unwrap();
    let replaced = LocalFiles.preview(&path, &mut cache).unwrap().unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &replaced));
    std::fs::write(&path, "#!script").unwrap();
    for p in [path.as_path(), dir.path(), Path::new("/dev/zero")] {
        assert!(LocalFiles.preview(p, &mut cache).unwrap().is_none());
    }
}

#[test]
fn preview_cache_evicts_old_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = crate::PreviewCache::default();
    let mut held = None;
    for i in 0..100 {
        let path = dir.path().join(i.to_string());
        std::fs::write(&path, png()).unwrap();
        let preview = LocalFiles.preview(&path, &mut cache).unwrap().unwrap();
        if i == 0 {
            held = Some(std::sync::Arc::downgrade(&preview));
        }
    }
    assert!(held.unwrap().upgrade().is_none());
}

#[test]
fn oversized_image_has_header_details_and_no_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unrelated.txt");
    let mut data = png();
    data[16..24].copy_from_slice(&[0, 0, 0x4e, 0x20, 0, 0, 0x27, 0x10]);
    std::fs::write(&path, data).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(64 * 1024 * 1024 + 1).unwrap();
    let preview = LocalFiles
        .preview(&path, &mut crate::PreviewCache::default())
        .unwrap()
        .unwrap();
    assert_eq!(preview.dimensions, Some((20_000, 10_000)));
    assert!(preview.thumbnail.is_none());
}

#[test]
fn a_media_file_replaced_with_a_fifo_cannot_block_preview() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("picture");
    std::fs::write(&path, png()).unwrap();
    let mut cache = crate::PreviewCache::default();
    assert!(LocalFiles.preview(&path, &mut cache).unwrap().is_some());
    std::fs::remove_file(&path).unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &path,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("mkfifo");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(LocalFiles.preview(&path, &mut cache).map(|h| h.is_none()));
    });
    assert!(rx.recv_timeout(STUCK).expect("preview blocked").unwrap());
}

#[test]
fn pdf_headers_take_priority_over_utf8_but_a_name_is_not_a_header() {
    for bytes in [b"%PDF-1.7\n%\xff\x00".as_slice(), b"%PDF-2.0\r\n%%EOF"] {
        let facts = sniff(bytes);
        assert_eq!(facts.kind, FileKind::Pdf);
        assert_eq!(facts.mime.as_deref(), Some("application/pdf"));
    }
    assert_eq!(kind_of("fake.pdf", b"%PDF-notes"), FileKind::Text);
    assert_eq!(kind_of("fake.pdf", b"\x7fELF\x00"), FileKind::Other);
}

#[test]
fn text_preview_checks_the_open_file_and_stops_at_a_character_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.md");
    let mut source = "a".repeat(TEXT_LIMIT - 1);
    source.push('é');
    std::fs::write(&path, &source).unwrap();
    let preview = LocalFiles.text_preview(&path).unwrap().unwrap();
    assert!(preview.truncated);
    assert_eq!(preview.text, &source[..TEXT_LIMIT - 1]);

    for invalid in [b"bad\x00".as_slice(), b"bad\xff", b"%PDF-1.7\n"] {
        std::fs::write(&path, invalid).unwrap();
        assert!(LocalFiles.text_preview(&path).unwrap().is_none());
    }
    std::fs::write(&path, "hello 🦀").unwrap();
    let preview = LocalFiles.text_preview(&path).unwrap().unwrap();
    assert_eq!(preview.text, "hello 🦀");
    assert!(!preview.truncated);
    assert!(LocalFiles.text_preview(dir.path()).unwrap().is_none());
}

#[test]
fn browser_source_is_bound_to_the_checked_document() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counter.HTM");
    let html = "<button>Count</button>";
    std::fs::write(&path, html).unwrap();
    let (source, before) = LocalFiles.html_preview(&path).unwrap().unwrap();
    assert_eq!(source.text, html);
    std::fs::write(&path, "x".repeat(TEXT_LIMIT + 10)).unwrap();
    let (source, after) = LocalFiles.html_preview(&path).unwrap().unwrap();
    assert_ne!(before, after);
    assert!(source.truncated);
    assert_eq!(source.text.len(), TEXT_LIMIT);
    for bad in [
        b"#! /bin/sh\n".as_slice(),
        b"a\0",
        b"[Desktop Entry]\n",
        b"%PDF-1.7\n",
    ] {
        std::fs::write(&path, bad).unwrap();
        assert!(LocalFiles.html_preview(&path).unwrap().is_none());
    }
    let mut data = vec![b'a'; TEXT_LIMIT + 4];
    data.push(255);
    std::fs::write(&path, data).unwrap();
    assert!(LocalFiles.html_preview(&path).unwrap().is_none());
    std::fs::write(&path, html).unwrap();
    let link = dir.path().join("other.html");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(LocalFiles.html_preview(&link).unwrap().is_none());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o651)).unwrap();
    assert!(LocalFiles.html_preview(&path).unwrap().is_none());
    let text = dir.path().join("counter.txt");
    std::fs::write(&text, html).unwrap();
    assert!(LocalFiles.html_preview(&text).unwrap().is_none());
}
