use super::*;
use crate::review::Oid;
use std::sync::Arc;
use witty_core::git::{Failure, File, Snapshot};

struct SelectionMap(&'static [u8]);
const FILE: SelectionMap = SelectionMap(b"-file\xff");
impl Selections for SelectionMap {
    fn oid(&self, _: &Oid) -> Result<String, Failure> {
        Err(Failure::Invalid)
    }
    fn path(&self, _: PathKey) -> Result<Vec<u8>, Failure> {
        Ok(self.0.to_vec())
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
            .resolve(&basis, &FILE)
            .is_ok()
    );
    for stale in [
        PathKey::status(36, 0, false),
        PathKey::status(37, 0, true),
        PathKey::status(37, 1, false),
    ] {
        assert!(
            request(Action::Stage, [stale].into())
                .resolve(&basis, &FILE)
                .is_err()
        );
    }
    assert!(
        request(Action::Delete, [key].into())
            .resolve(&basis, &FILE)
            .is_err()
    );
    assert!(
        request(Action::Unstage, [key].into())
            .resolve(&basis, &FILE)
            .is_err()
    );
    assert!(
        request(Action::Discard, [key, key].into())
            .resolve(&basis, &FILE)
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
    assert!(request.resolve(&board(), &FILE).is_err());
}

#[test]
fn malformed_draft_is_refused_and_debug_text_is_private() {
    let draft = Request::Commit(Box::new(Commit {
        message: WireText::cut("private message\0"),
        ..Commit::default()
    }));
    assert!(!format!("{draft:?}").contains("private"));
    assert!(draft.resolve(&board(), &FILE).is_err());
}

#[test]
fn nested_repository_requires_a_current_untracked_directory_handle() {
    let mut basis = board();
    let key = PathKey::status(37, 0, false);
    let request = Request::TrashRepository(key);
    assert!(request.resolve(&basis, &FILE).is_err());
    let directory = SelectionMap(b"nested/");
    let file = &mut Arc::make_mut(&mut basis.board).files[0];
    file.path = directory.0.to_vec();
    file.xy = *b"??";
    assert!(matches!(
        request.resolve(&basis, &directory),
        Ok(core::Request::TrashRepository(0))
    ));
    assert!(request.resolve(&basis, &FILE).is_err());
    for stale in [
        PathKey::status(36, 0, false),
        PathKey::status(37, 0, true),
        PathKey::status(37, 1, false),
    ] {
        assert!(
            Request::TrashRepository(stale)
                .resolve(&basis, &directory)
                .is_err()
        );
    }
    assert!(
        Request::Files {
            action: Action::Delete,
            paths: [key].into()
        }
        .resolve(&basis, &directory)
        .is_err()
    );
}
