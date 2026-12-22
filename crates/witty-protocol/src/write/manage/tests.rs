//! The indices of these typed wire variants are part of the protocol.

use super::*;
use crate::review::PathKey;
use witty_core::git::{Failure, Snapshot};

fn pinned<T>(value: &T, expected: &[u8])
where
    T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug,
{
    let bytes = postcard::to_stdvec(value).unwrap();
    assert_eq!(bytes, expected);
    assert_eq!(&postcard::from_bytes::<T>(expected).unwrap(), value);
}

#[test]
fn management_operations_have_stable_wire_bytes() {
    let name = || Name::cut("a");
    let oid = || Oid::cut("b");
    let msg = || Message::cut("m");
    pinned(
        &Request::Branch {
            name: name(),
            at: oid(),
            switch: true,
        },
        &[0, 1, b'a', 1, b'b', 1],
    );
    pinned(
        &Request::Rename {
            row: 4,
            name: name(),
        },
        &[1, 4, 1, b'a'],
    );
    pinned(&Request::Switch(3), &[2, 3]);
    pinned(&Request::Detach(oid()), &[3, 1, b'b']);
    pinned(
        &Request::Track {
            local: 1,
            remote: 2,
        },
        &[4, 1, 2],
    );
    pinned(
        &Request::Checkout {
            remote: 2,
            name: name(),
        },
        &[5, 2, 1, b'a'],
    );
    pinned(
        &Request::Tag {
            name: name(),
            at: oid(),
            tag: Tag::Lightweight,
        },
        &[6, 1, b'a', 1, b'b', 0],
    );
    pinned(&Tag::Annotated(msg()), &[1, 1, b'm']);
    pinned(&Tag::Signed(msg()), &[2, 1, b'm']);
    pinned(&Request::Delete(1), &[7, 1]);
    pinned(
        &Request::Protect {
            row: 2,
            enabled: Some(false),
        },
        &[8, 2, 1, 0],
    );
}

#[test]
fn selected_stash_appends_a_bounded_message_after_prune() {
    pinned(
        &Request::SelectedStash {
            message: Message::cut("m"),
            files: [1u32, 2].into(),
        },
        &[14, 1, b'm', 2, 1, 2],
    );
    let rows = postcard::to_stdvec(&(14u8, "", vec![0u32; MAX_FILES + 1])).unwrap();
    assert!(postcard::from_bytes::<Request>(&rows).is_err());
}

#[test]
fn stash_worktree_and_detail_packets_have_stable_wire_bytes() {
    let name = || Name::cut("a");
    let oid = || Oid::cut("b");
    let msg = || Message::cut("m");
    let path = || WirePath::new("/p").unwrap();
    pinned(
        &Request::Save {
            message: msg(),
            untracked: true,
            files: [1u32, 2].into(),
        },
        &[9, 1, b'm', 1, 2, 1, 2],
    );
    pinned(
        &Request::Stash {
            row: 2,
            action: Stash::Inspect(crate::review::Options::default()),
        },
        &[10, 2, 0, 3, 0, 0],
    );
    pinned(&Stash::Drop, &[1]);
    pinned(&Stash::Apply(true), &[2, 1]);
    pinned(&Stash::Pop(false), &[3, 0]);
    pinned(&Stash::Branch(name()), &[4, 1, b'a']);
    pinned(
        &Request::Add {
            row: 3,
            path: path(),
            local: None,
        },
        &[11, 3, 2, b'/', b'p', 0],
    );
    pinned(
        &Request::Tree {
            row: 3,
            action: Tree::Lock(name()),
        },
        &[12, 3, 0, 1, b'a'],
    );
    pinned(&Tree::Unlock, &[1]);
    pinned(&Tree::Move(path()), &[2, 2, b'/', b'p']);
    pinned(&Tree::Remove, &[3]);
    pinned(&Request::Prune, &[13]);
    pinned(
        &Details::Protection {
            name: name(),
            enabled: true,
        },
        &[0, 1, b'a', 1],
    );
    pinned(
        &Details::Stash {
            at: oid(),
            text: WireText::cut("d"),
            truncated: false,
        },
        &[1, 1, b'b', 1, b'd', 0],
    );
}

struct Empty;
impl Selections for Empty {
    fn oid(&self, _: &Oid) -> Result<String, Failure> {
        Err(Failure::Invalid)
    }
    fn path(&self, _: PathKey) -> Result<Vec<u8>, Failure> {
        Err(Failure::Invalid)
    }
}

#[test]
fn reject_unpublished_selections_and_overlong_packets_before_prepare() {
    let basis = Basis {
        generation: 1,
        board: Snapshot::default().into(),
        patch: None,
        ticket: None,
    };
    for req in [
        Request::Detach(Oid::cut("f".repeat(40))),
        Request::Switch(0),
        Request::Tree {
            row: 0,
            action: Tree::Remove,
        },
        Request::Save {
            message: Message::default(),
            untracked: true,
            files: [0u32].into(),
        },
        Request::Stash {
            row: 0,
            action: Stash::Drop,
        },
    ] {
        assert!(req.resolve(&basis, &Empty).is_err());
    }
    let msg =
        postcard::to_stdvec(&(9u8, "a".repeat(core::MESSAGE_BYTES + 1), true, vec![0u32])).unwrap();
    assert!(postcard::from_bytes::<Request>(&msg).is_err());
    let rows = postcard::to_stdvec(&(9u8, "", true, vec![0u32; MAX_FILES + 1])).unwrap();
    assert!(postcard::from_bytes::<Request>(&rows).is_err());
    let private = Request::Save {
        message: Message::cut("a private draft"),
        untracked: false,
        files: [1u32].into(),
    };
    assert!(!format!("{private:?}").contains("private draft"));
}

#[test]
fn branch_and_tag_menu_actions_have_stable_wire_bytes() {
    pinned(
        &Request::FastForward {
            local: 3,
            remote: 5,
        },
        &[15, 3, 5],
    );
    pinned(&Request::InspectTag(2), &[16, 2]);
    pinned(
        &Details::Tag {
            row: 2,
            text: Message::cut("x"),
        },
        &[2, 2, 1, b'x'],
    );
}

#[test]
fn a_new_worktree_branch_accepts_local_or_remote_bases_only() {
    use witty_core::git::Reference;
    for (kind, name, named, unchanged) in [
        (RefKind::Branch, "main", true, true),
        (RefKind::RemoteBranch, "origin/main", true, false),
        (RefKind::Tag, "release", false, false),
        (RefKind::Stash, "stash@{0}", false, false),
    ] {
        let mut board = Snapshot::default();
        let oid = "a".repeat(40);
        board.references.push(Reference {
            kind,
            name: name.into(),
            oid: Some(oid.clone()),
        });
        board.manage.refs.push(Some(core::Tip {
            name: name.into(),
            oid,
        }));
        let basis = Basis {
            generation: 1,
            board: board.into(),
            patch: None,
            ticket: None,
        };
        for (local, valid) in [(Some(Name::cut("topic")), named), (None, unchanged)] {
            let request = Request::Add {
                row: 0,
                path: WirePath::new("/work/topic").unwrap(),
                local,
            };
            assert_eq!(request.resolve(&basis, &Empty).is_ok(), valid, "{kind:?}");
        }
    }
}
