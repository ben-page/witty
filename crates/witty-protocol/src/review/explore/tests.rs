//! Hand-pinned variant bytes, raw-path isolation and worst-case frame size.

#![allow(clippy::unwrap_used)]

use super::*;
use crate::review::Publication;

fn pin<T: Serialize + serde::de::DeserializeOwned + Eq + std::fmt::Debug>(value: &T, bytes: &[u8]) {
    assert_eq!(postcard::to_allocvec(value).unwrap(), bytes);
    assert_eq!(postcard::from_bytes::<T>(bytes).unwrap(), *value);
}

#[test]
fn requests_and_answers_keep_their_bytes() {
    fn request(r: &Request) {
        let bytes: &[u8] = match r {
            Request::Tree { .. } => &[0, 1, b'a', 1, 2, 3, 0, 0, 0, 0],
            Request::Files { .. } => &[1, 0, 1, b'a', 0, 0],
            Request::Content { .. } => &[2, 1, b'a', 2, 3, 1, 1, 0],
            Request::Parent { .. } => &[3, 1, b'a', 2, 3, 1, b'b', 4, 5, 9, 1],
        };
        pin(r, bytes);
    }
    fn page(p: &Page) {
        let bytes: &[u8] = match p {
            Page::Tree(_) => &[0, 1, b'a', 0, 0, 0, 3, 1, 1, 0, 0, 0],
            Page::Files(_) => &[1, 0, 1, b'a', 0, 0, 0, 3, 1, 1],
            Page::Content(_) => &[2, 1, b'a', 2, 3, 1, b'f', 1, 1, 0, 2, 3, 0, 1, 4, 0, 1, 2],
        };
        pin(p, bytes);
    }
    let at = Oid::cut("a");
    let path = NamedPath {
        key: PathKey {
            request: 2,
            index: 3,
        },
        label: WireText::cut("f"),
    };
    let range = Comparison::commit(at.clone());
    request(&Request::tree(at.clone(), Some(path.clone())));
    request(&Request::files(range.clone()));
    request(&Request::blame(at.clone(), &path));
    request(&Request::Parent {
        at: at.clone(),
        path: path.key,
        source: Oid::cut("b"),
        source_path: PathKey {
            request: 4,
            index: 5,
        },
        line: 9,
        expanded: true,
    });
    page(&Page::Tree(Tree {
        at: at.clone(),
        folder: None,
        parent: None,
        sort: TreeSort::default(),
        entries: WireVec::default(),
        page: 3,
        more: true,
        incomplete: true,
    }));
    page(&Page::Files(Files {
        range,
        base: None,
        changes: WireVec::default(),
        page: 3,
        more: true,
        incomplete: true,
    }));
    page(&Page::Content(Content {
        at,
        path,
        blame: true,
        line: 1,
        expanded: false,
        mode: 2,
        size: 3,
        format: Format::Text,
        first: 1,
        total: 4,
        anchor: Anchor::Nearest,
        lines: WireVec::default(),
        incomplete: true,
    }));
    for anchor in [
        Anchor::Requested,
        Anchor::Matched,
        Anchor::Nearest,
        Anchor::Limited,
    ] {
        let index = match anchor {
            Anchor::Requested => 0,
            Anchor::Matched => 1,
            Anchor::Nearest => 2,
            Anchor::Limited => 3,
        };
        pin(&anchor, &[index]);
    }
    for kind in [Format::Text, Format::Binary, Format::Image] {
        let index = match kind {
            Format::Text => 0,
            Format::Binary => 1,
            Format::Image => 2,
        };
        pin(&kind, &[index]);
    }
}

#[test]
fn publishing_a_tree_does_not_authorize_blob_or_submodule_ids_as_commits() {
    let mut p = Publication::new(5);
    let blob = "b".repeat(40);
    let path = b"top/next/\xff".to_vec();
    let page = Page::publish(
        &domain::Page::Tree(domain::Tree {
            at: "a".repeat(40),
            folder: Some(b"top/next".to_vec()),
            sort: TreeSort::default(),
            page: 0,
            more: false,
            entries: vec![domain::Entry {
                path: path.clone(),
                mode: 0o160_000,
                oid: blob.clone(),
                size: None,
            }],
            incomplete: false,
        }),
        &mut p,
    );
    assert!(p.contains(page.focus_oid()));
    assert!(!p.contains(&blob));
    let Page::Tree(tree) = page else { panic!() };
    assert_eq!(p.lookup(tree.parent.unwrap().key), Some(b"top".as_slice()));
    let item = &tree.entries[0].path;
    assert_eq!(p.lookup(item.key), Some(path.as_slice()));
    assert_eq!(item.label, "top/next/\\xff");
    let encoded = postcard::to_allocvec(&Request::blob(tree.at, item)).unwrap();
    assert!(!encoded.windows(3).any(|w| w == b"top"));
}

#[test]
fn largest_blame_and_rename_lists_fit_a_server_frame() {
    let path = NamedPath {
        key: PathKey {
            request: u64::MAX,
            index: u32::MAX,
        },
        label: WireText::cut("x".repeat(16384)),
    };
    let at = Oid::cut("a".repeat(64));
    let row = Line {
        text: WireText::cut("x".repeat(MAX_LINE)),
        origin: Some(Box::new(Origin {
            at: at.clone(),
            path: path.clone(),
            line: u32::MAX,
            author: WireText::cut("A".repeat(256)),
            summary: WireText::cut("S".repeat(1024)),
            previous: Some(Previous {
                at: at.clone(),
                path: path.clone(),
            }),
        })),
    };
    let check = |page: Page| {
        let encoded = postcard::to_allocvec(&page).unwrap();
        assert!(encoded.len() + 1024 < crate::MAX_SERVER_FRAME);
    };
    check(Page::Content(Content {
        at: at.clone(),
        path: path.clone(),
        blame: true,
        line: u32::MAX,
        expanded: true,
        mode: u32::MAX,
        size: u64::MAX,
        format: Format::Text,
        first: u32::MAX,
        total: u32::MAX,
        anchor: Anchor::Limited,
        lines: WireVec::try_new(vec![row; PAGE_LINES]).unwrap(),
        incomplete: true,
    }));
    check(Page::Files(Files {
        range: Comparison {
            from: Some(at.clone()),
            to: at.clone(),
            merge_base: true,
        },
        base: Some(at),
        page: u16::MAX,
        more: true,
        changes: WireVec::try_new(vec![
            Change {
                path: path.clone(),
                original: Some(path),
                status: b'R',
                before: u32::MAX,
                after: u32::MAX,
            };
            MAX_FILES
        ])
        .unwrap(),
        incomplete: true,
    }));
}
