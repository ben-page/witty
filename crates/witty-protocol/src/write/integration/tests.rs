use super::*;
use std::sync::Arc;
use witty_core::git::{Failure, File, Snapshot};

struct Selected;

impl Selections for Selected {
    fn oid(&self, id: &Oid) -> Result<String, Failure> {
        if id.starts_with('a') {
            Ok(id.to_string())
        } else {
            Err(Failure::Invalid)
        }
    }

    fn path(&self, key: PathKey) -> Result<Vec<u8>, Failure> {
        if key.index == 0 {
            Ok(b"\xfffile".to_vec())
        } else {
            Err(Failure::Invalid)
        }
    }
}

fn basis() -> Basis {
    Basis {
        generation: 4,
        board: Arc::new(Snapshot {
            files: vec![File {
                path: b"\xfffile".to_vec(),
                original: None,
                conflict: true,
                xy: *b"UU",
            }],
            ..Snapshot::default()
        }),
        ticket: Some((
            7,
            Arc::new(domain::Ticket {
                path: b"\xfffile".to_vec(),
                proof: b"server evidence".to_vec(),
            }),
        )),
        patch: None,
    }
}

#[test]
fn only_the_current_status_row_and_active_ticket_may_edit() {
    let mut basis = basis();
    let open = Request::Open(PathKey::status(4, 0, false));
    assert_eq!(
        open.resolve(&basis, &Selected).unwrap(),
        domain::Request::Open(b"\xfffile".to_vec())
    );
    for key in [
        PathKey::status(3, 0, false),
        PathKey::status(4, 0, true),
        PathKey::status(4, 1, false),
    ] {
        assert!(Request::Open(key).resolve(&basis, &Selected).is_err());
    }
    Arc::make_mut(&mut basis.board).files[0].conflict = false;
    assert!(open.resolve(&basis, &Selected).is_err());
    assert!(Request::Reload(6).resolve(&basis, &Selected).is_err());
    assert!(Request::Reload(7).resolve(&basis, &Selected).is_ok());
    assert!(
        Request::Resolve {
            ticket: 6,
            resolution: Resolution::Mark
        }
        .resolve(&basis, &Selected)
        .is_err()
    );
}

#[test]
fn unknown_commit_and_invalid_sequence_shapes_are_rejected() {
    for id in ["a".repeat(40), "b".repeat(40), "a".into()] {
        let request = Request::Start {
            mode: Mode::Rebase,
            targets: WireVec::cut(vec![Oid::cut(&id)]),
            mainline: None,
        };
        assert_eq!(
            request.resolve(&basis(), &Selected).is_ok(),
            id == "a".repeat(40)
        );
    }
}

#[test]
fn resolver_wire_is_bounded_and_privacy_preserving() {
    let text = "s".repeat(MAX_RESULT);
    let request = Request::Resolve {
        ticket: 7,
        resolution: Resolution::Save(Draft(WireText::try_new(&text).unwrap())),
    };
    let bytes = postcard::to_allocvec(&request).unwrap();
    assert!(bytes.len() < 6 * 1024 * 1024);
    assert_eq!(postcard::from_bytes::<Request>(&bytes).unwrap(), request);
    assert!(!format!("{request:?}").contains("ssss"));
    let source = domain::Source {
        oid: "b".repeat(64),
        mode: 0o100_644,
        body: domain::Body::Text(text.clone()),
    };
    let details = Details::from(&domain::Details {
        guard: basis().ticket.unwrap().1.as_ref().clone(),
        label: String::new(),
        head: Some("a".repeat(64)),
        ongoing: domain::Ongoing::default(),
        stages: std::array::from_fn(|_| Some(source.clone())),
        working: domain::Body::Text(text),
    });
    let bytes = postcard::to_allocvec(&details).unwrap();
    assert!(bytes.len() < 8 * 1024 * 1024);
    assert_eq!(postcard::from_bytes::<Details>(&bytes).unwrap(), details);
    assert!(!bytes.windows(15).any(|w| w == b"server evidence"));
    assert!(!format!("{details:?}").contains("ssss"));
}

#[test]
fn progress_and_supported_actions_agree_with_the_worktree() {
    let state = Ongoing::from(&domain::Ongoing {
        kind: Kind::Rebase,
        progress: Some((2, 7)),
        unresolved: true,
        ..domain::Ongoing::default()
    });
    assert!(state.label().contains("2/7"));
    assert!(state.permits(Action::Skip));
    assert!(!state.permits(Action::Continue));
}
