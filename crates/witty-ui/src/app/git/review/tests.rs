//! Exercise navigation without a repository or renderer.
//! The `refresh` tests cover changes of revision, listing, page and file group.
use super::*;

fn oid(head: char) -> Oid {
    Oid::cut(head.to_string().repeat(40))
}

#[test]
fn back_and_forward_restore_the_same_origin_with_its_filter_and_selection() {
    let mut r = Review::default();
    r.here.commit = Some(oid('a'));
    r.here.page = Some(Box::new(history::Request::branch(oid('c'))));
    r.here.filter = "filtered".to_owned();
    let start = r.here.clone();
    r.visit(Location {
        commit: Some(oid('b')),
        ..Location::default()
    });
    let second = r.here.clone();
    assert!(r.go(true));
    assert_eq!(r.here, start);
    assert!(r.go(false));
    assert_eq!(r.here, second);
    assert!(r.go(true));
    r.visit(Location {
        commit: Some(oid('c')),
        ..Location::default()
    });
    assert!(!r.go(false));
    assert!(r.go(true));
    assert_eq!(r.here, start);
}

fn at_history() -> crate::app::git::state::View {
    use witty_protocol::{
        GitAnswer, GitCommit, GitPageView, GitQuery, GitSnapshot, TabContentView, TabView, WirePath,
    };
    let mut view = crate::app::git::state::View::new(&TabView {
        content: TabContentView::Git {
            folder: WirePath::new("/example"),
            source: None,
            page: GitPageView::History,
        },
        ..TabView::default()
    })
    .expect("Git view");
    view.receive(
        1,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::new(GitSnapshot {
            head: Some(oid('a')),
            commits: [
                GitCommit {
                    oid: oid('a'),
                    ..GitCommit::default()
                },
                GitCommit {
                    oid: oid('b'),
                    ..GitCommit::default()
                },
            ]
            .into(),
            ..GitSnapshot::default()
        })),
    );
    view
}

#[test]
fn tree_and_blame_navigation_restore_the_graph_and_preserve_the_frozen_walk() {
    use witty_protocol::{GitAnswer, GitQuery};
    let mut view = at_history();
    view.navigate(Intent::Inspect(oid('b')));
    view.history.search = "subject".into();
    view.navigate(Intent::Tree {
        at: oid('b'),
        folder: None,
    });
    assert!(matches!(
        view.next_read(0.0, true),
        Some(GitQuery::Explore(_))
    ));
    view.navigate(Intent::Blame {
        at: oid('b'),
        path: NamedPath::default(),
    });
    assert!(matches!(
        view.next_read(0.1, true),
        Some(GitQuery::Explore(_))
    ));
    view.navigate(Intent::Back);
    assert!(
        matches!(view.next_read(0.2,true),Some(GitQuery::Explore(q)) if matches!(*q,explore::Request::Tree{..}))
    );
    view.navigate(Intent::Back);
    assert_eq!(view.next_read(0.3, true), Some(GitQuery::Commit(1)));
    assert_eq!(view.history.search, "subject");
    assert_eq!(view.next_read(8.0, true), Some(GitQuery::CheckWalk));
    view.receive(2, &GitQuery::CheckWalk, GitAnswer::Moved(true));
    assert!(view.review.moved);
    assert_eq!(view.selected(), Some(GitQuery::Commit(1)));
}

#[test]
fn an_unloaded_history_page_is_requested_before_its_selected_patch() {
    use witty_protocol::{GitAnswer, GitCommit, GitQuery};
    let mut view = at_history();
    let request = history::Request {
        offset: 128,
        ..history::Request::first()
    };
    view.navigate(Intent::History(request.clone()));
    let q = view.next_read(0.0, true).expect("page");
    assert_eq!(q, GitQuery::History(Box::new(request.clone())));
    view.receive(
        3,
        &q,
        GitAnswer::History(Box::new(history::Page {
            commits: [GitCommit {
                oid: oid('e'),
                ..GitCommit::default()
            }]
            .into(),
            request,
            ..history::Page::default()
        })),
    );
    assert!(matches!(view.next_read(0.1,true),Some(GitQuery::Compare(p)) if p.range.to==oid('e')));
    view.navigate(Intent::Back);
    assert_eq!(view.next_read(0.2, true), Some(GitQuery::Commit(0)));
}

#[test]
fn selecting_a_merge_parent_keeps_comparison_order_and_navigation() {
    use witty_protocol::GitQuery;
    let mut view = at_history();
    let range = Comparison {
        from: Some(oid('b')),
        to: oid('a'),
        merge_base: false,
    };
    view.navigate(Intent::Range(range.clone()));
    assert!(matches!(view.next_read(0.0,true),Some(GitQuery::Compare(p)) if p.range==range));
    view.navigate(Intent::Back);
    assert_eq!(view.next_read(0.1, true), Some(GitQuery::Commit(0)));
}

#[test]
fn selection_change_discards_queued_diff_work_and_late_editor_answers() {
    use witty_protocol::{GitAnswer, GitQuery, WirePath, WireText};
    let mut view = at_history();
    view.receive(
        2,
        &GitQuery::Commit(0),
        GitAnswer::Preview {
            text: WireText::cut("old selection"),
            truncated: false,
        },
    );
    assert!(view.preparing.is_some());
    view.navigate(Intent::Inspect(oid('b')));
    assert!(view.preparing.is_none());
    view.receive(
        3,
        &GitQuery::Commit(1),
        GitAnswer::Editor(WirePath::new("/elsewhere").expect("fits")),
    );
    assert!(view.review.editor.is_none());
}

#[test]
fn returning_from_a_frozen_walk_reads_current_status_before_old_rows() {
    use witty_protocol::{GitAnswer, GitFile, GitPageView, GitQuery, GitSnapshot, WireText};
    let mut view = at_history();
    view.start(3, &GitQuery::Refresh, 0.0);
    view.pending = None;
    let mut data = view.board.take().expect("board").data;
    data.files = [GitFile {
        path: WireText::cut("removed-in-another-window"),
        xy: *b".M",
        original: None,
        conflict: false,
    }]
    .into();
    view.receive(3, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    assert_eq!(view.next_read(0.1, true), Some(GitQuery::Commit(0)));
    let poll = view.next_read(6.0, true).expect("poll");
    assert_eq!(poll, GitQuery::CheckWalk);
    view.start(4, &poll, 6.0);
    view.pending = None;
    view.receive(4, &poll, GitAnswer::Moved(false));
    view.switch(GitPageView::Changes);
    assert_eq!(view.next_read(6.1, true), Some(GitQuery::Refresh));
    view.receive(
        5,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::<GitSnapshot>::default()),
    );
    assert!(view.selected().is_none());
}

#[test]
fn a_page_with_moved_refs_waits_for_the_refresh_limit_then_reloads() {
    use witty_protocol::{GitAnswer, GitQuery};
    let mut view = at_history();
    view.start(2, &GitQuery::Refresh, 5.);
    view.pending = None;
    let data = view.board.take().expect("board").data;
    view.receive(2, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    let request = history::Request {
        offset: 128,
        ..history::Request::first()
    };
    view.navigate(Intent::History(request.clone()));
    let query = view.next_read(5.1, true).expect("older page");
    view.receive(
        3,
        &query,
        GitAnswer::History(Box::new(history::Page {
            request,
            moved: true,
            ..history::Page::default()
        })),
    );
    assert_eq!(view.next_read(5.9, true), None);
    assert_eq!(view.next_read(6., true), Some(GitQuery::Refresh));
}

#[test]
fn browser_refreshes_after_a_ref_change_only_while_focused() {
    use witty_protocol::{GitAnswer, GitPageView, GitQuery};
    let mut view = at_history();
    view.switch(GitPageView::Browser);
    view.start(2, &GitQuery::CheckWalk, 5.);
    view.pending = None;
    view.receive(2, &GitQuery::CheckWalk, GitAnswer::Moved(true));
    assert_eq!(view.next_read(5.9, true), None);
    assert_eq!(view.next_read(6., false), None);
    assert_eq!(view.next_read(6.1, true), Some(GitQuery::Refresh));
}

mod refresh;
