//! The controller only accepts raw paths and objects previously advertised in this view.

use super::*;
use witty_core::git::{Commit, File, Snapshot};

fn sample() -> Rows {
    Rows::new(
        TabId::from(3),
        7,
        Snapshot {
            files: vec![File {
                path: b"file\xff".to_vec(),
                original: None,
                conflict: false,
                xy: *b".M",
            }],
            commits: vec![Commit {
                oid: "a".repeat(40),
                parents: vec!["b".repeat(40)],
                subject: String::new(),
                author: String::new(),
                date: String::new(),
                refs: String::new(),
            }],
            ..Snapshot::default()
        },
    )
}

#[test]
fn authorizes_published_revisions_and_paths_until_eviction_only() {
    let mut rows = sample();
    assert_eq!(
        rows.path(PathKey {
            request: 7,
            index: 0
        })
        .expect("status"),
        b"file\xff"
    );
    assert_eq!(
        rows.path(PathKey {
            request: 7,
            index: 1
        }),
        Err(Failure::Invalid)
    );
    for name in ["a", "b"] {
        let id = name.repeat(40);
        assert_eq!(rows.oid(&Oid::cut(&id)).expect("commit"), id);
    }
    let other = Oid::cut("c".repeat(64));
    assert_eq!(rows.oid(&other), Err(Failure::Invalid));
    let mut p = Publication::new(8);
    let _ = p.oid(&other);
    let file = p.path(b"the old name");
    rows.remember(p);
    assert_eq!(rows.oid(&other).expect("published"), other.as_str());
    assert_eq!(rows.path(file.key).expect("exact"), b"the old name");
    assert!(sample().path(file.key).is_err());
    assert!(rows.oid(&Oid::cut("main~")).is_err());
    for i in 0..MAX_REPLIES {
        rows.remember(Publication::new(u64::try_from(i).expect("fits") + 10));
    }
    assert!(rows.path(file.key).is_err());
    assert!(rows.oid(&other).is_err());
    assert_eq!(
        rows.path(PathKey {
            request: 7,
            index: 0
        })
        .expect("board survives"),
        b"file\xff"
    );
}

#[test]
fn the_original_name_of_a_status_rename_is_addressable_even_if_display_is_lossy() {
    let mut rows = sample();
    Arc::make_mut(&mut rows.basis.board).files[0].original = Some(b"old\xfe".to_vec());
    Arc::make_mut(&mut rows.basis.board).files[0].xy = *b"R.";
    let old = PathKey::status(7, 0, true);
    assert_eq!(rows.path(old).expect("original"), b"old\xfe");
    assert_eq!(
        rows.path(PathKey::status(7, 0, false)).expect("current"),
        b"file\xff"
    );
    assert!(sample().path(old).is_err());
}

#[test]
fn recovery_list_grants_only_the_latest_candidates() {
    use witty_core::git::{recovery, write};
    let mut rows = sample();
    let old = Oid::cut("c".repeat(40));
    assert!(rows.oid(&old).is_err());
    let log = |entries| write::Details::Recovery(Box::new(recovery::Details::Log(entries)));
    rows.remember_details(
        8,
        &log(vec![recovery::Entry {
            oid: old.to_string(),
            label: "old".into(),
        }]),
    );
    assert_eq!(rows.oid(&old).expect("published"), old.as_str());
    rows.remember_details(9, &log(vec![]));
    assert!(rows.oid(&old).is_err());
}
