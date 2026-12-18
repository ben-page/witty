use super::*;
use crate::review::Oid;
use std::sync::Arc;
use witty_core::git::{Failure, File, Snapshot};

struct SelectionMap;
impl Selections for SelectionMap {
    fn oid(&self, _: &Oid) -> Result<String, Failure> {
        Err(Failure::Invalid)
    }
    fn path(&self, _: PathKey) -> Result<Vec<u8>, Failure> {
        Ok(b"-file\xff".to_vec())
    }
}

fn board() -> Basis {
    let file = File {
        xy: *b".M",
        path: b"-file\xff".to_vec(),
        original: None,
        conflict: false,
    };
    Basis {
        generation: 37,
        board: Arc::new(Snapshot {
            files: vec![file],
            ..Snapshot::default()
        }),
        patch: None,
        ticket: None,
    }
}

#[test]
fn exact_current_file_key_and_group_are_required() {
    let basis = board();
    let request = |action, paths| Request::Files { action, paths };
    let key = PathKey::status(37, 0, false);
    assert!(
        request(Action::Stage, [key].into())
            .resolve(&basis, &SelectionMap)
            .is_ok()
    );
    for stale in [
        PathKey::status(36, 0, false),
        PathKey::status(37, 0, true),
        PathKey::status(37, 1, false),
    ] {
        assert!(
            request(Action::Stage, [stale].into())
                .resolve(&basis, &SelectionMap)
                .is_err()
        );
    }
    assert!(
        request(Action::Delete, [key].into())
            .resolve(&basis, &SelectionMap)
            .is_err()
    );
    assert!(
        request(Action::Unstage, [key].into())
            .resolve(&basis, &SelectionMap)
            .is_err()
    );
    assert!(
        request(Action::Discard, [key, key].into())
            .resolve(&basis, &SelectionMap)
            .is_err()
    );
}

#[test]
fn missing_review_or_empty_selection_never_resolves_to_a_file() {
    let request = Request::Partial {
        action: Action::Stage,
        review: 9,
        selection: Selection::Lines([12].into()),
    };
    assert!(request.resolve(&board(), &SelectionMap).is_err());
}

#[test]
fn malformed_draft_is_refused_and_debug_text_is_private() {
    let draft = Request::Commit(Box::new(Commit {
        message: WireText::cut("private message\0"),
        ..Commit::default()
    }));
    assert!(!format!("{draft:?}").contains("private"));
    assert!(draft.resolve(&board(), &SelectionMap).is_err());
}
