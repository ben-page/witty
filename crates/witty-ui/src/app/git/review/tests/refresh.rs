use super::*;
use witty_protocol::{GitAnswer, GitCommit, GitPageView, GitQuery, GitSnapshot, WireText};

fn refresh(view: &mut crate::app::git::state::View, commits: &str) {
    let rows = commits
        .chars()
        .map(|ch| GitCommit {
            oid: oid(ch),
            ..GitCommit::default()
        })
        .collect::<Vec<_>>();
    view.start(10, &GitQuery::Refresh, 1.);
    view.pending = None;
    view.receive(
        10,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::new(GitSnapshot {
            head: rows.first().map(|c| c.oid.clone()),
            commits: witty_protocol::WireVec::cut(rows),
            ..GitSnapshot::default()
        })),
    );
}

#[test]
fn changes_keeps_the_comparison_and_navigation_when_a_new_tip_arrives() {
    let mut view = at_history();
    view.navigate(Intent::Mark(oid('b')));
    view.navigate(Intent::Compare {
        to: oid('a'),
        merge_base: false,
    });
    view.navigate(Inspector::Changes.open(oid('b')));
    view.navigate(Intent::Back);
    let expected = view.selected();
    refresh(&mut view, "cab");
    assert_eq!(view.selected(), expected);
    assert_eq!(view.review.marked, Some(oid('b')));
    view.navigate(Intent::Forward);
    assert_eq!(
        view.selected(),
        Some(GitQuery::Explore(Box::new(explore::Request::files(
            Comparison::commit(oid('b'))
        ))))
    );
}

#[test]
fn history_tree_stays_selected_even_when_the_revision_disappears() {
    let mut view = at_history();
    view.navigate(Inspector::Tree.open(oid('b')));
    refresh(&mut view, "cab");
    assert_eq!(view.review.here.commit, Some(oid('b')));
    refresh(&mut view, "ca");
    assert_eq!(
        view.next_read(2., true),
        Some(GitQuery::Explore(Box::new(explore::Request::tree(
            oid('c'),
            None
        ))))
    );
}

#[test]
fn refreshing_working_copy_keeps_the_history_inspector_and_the_working_patch() {
    let mut view = at_history();
    view.navigate(Inspector::Changes.open(oid('b')));
    view.switch(GitPageView::Changes);
    let mut data = view.board.as_ref().unwrap().data.clone();
    data.files = [witty_protocol::GitFile {
        path: WireText::cut("src"),
        xy: *b".M",
        original: None,
        conflict: false,
    }]
    .into();
    view.receive(4, &GitQuery::Refresh, GitAnswer::Snapshot(data.clone()));
    view.preview = Some(crate::app::git::diff::Patch::new(String::new(), false));
    view.receive(5, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    assert!(view.preview.is_some());
    view.switch(GitPageView::History);
    assert!(view.review.inspector() == Inspector::Changes);
    assert_eq!(view.review.here.commit, Some(oid('b')));
}

#[test]
fn refresh_replays_the_filtered_page_before_reopening_its_inspector() {
    let mut view = at_history();
    let mut request = history::Request {
        offset: 128,
        ..history::Request::first()
    };
    request.filter.message = WireText::cut("match");
    let page = |ch| {
        GitAnswer::History(Box::new(history::Page {
            request: request.clone(),
            commits: [GitCommit {
                oid: oid(ch),
                ..GitCommit::default()
            }]
            .into(),
            ..history::Page::default()
        }))
    };
    view.navigate(Intent::History(request.clone()));
    let query = view.next_read(0., true).unwrap();
    view.receive(2, &query, page('e'));
    view.navigate(Inspector::Changes.open(oid('e')));
    view.history.search = "quick".into();
    view.reveal = false;
    refresh(&mut view, "cab");
    assert_eq!(view.next_read(2., true), Some(query.clone()));
    view.receive(11, &query, page('f'));
    assert_eq!(
        view.next_read(2.1, true),
        Some(GitQuery::Explore(Box::new(explore::Request::files(
            Comparison::commit(oid('f'))
        ))))
    );
    assert_eq!(view.history.search, "quick");
    assert!(!view.reveal);
}

fn path(request: u64, label: &str) -> NamedPath {
    NamedPath {
        key: PathKey {
            request,
            index: u32::from(label == "before"),
        },
        label: WireText::cut(label),
    }
}

#[test]
fn refresh_reopens_a_changed_file_with_fresh_rename_handles_only() {
    let mut view = at_history();
    let range = Comparison::commit(oid('b'));
    let list = explore::Request::Files {
        range: range.clone(),
        page: 2,
    };
    let files = |id| {
        GitAnswer::Explore(Box::new(explore::Page::Files(explore::Files {
            range: range.clone(),
            changes: [explore::Change {
                path: path(id, "after"),
                original: Some(path(id, "before")),
                status: b'R',
                before: 0,
                after: 0,
            }]
            .into(),
            page: 2,
            base: None,
            more: false,
            incomplete: false,
        })))
    };
    view.navigate(Intent::Explore(list.clone()));
    let query = view.next_read(0., true).unwrap();
    view.receive(2, &query, files(2));
    view.navigate(Intent::Patch {
        range: range.clone(),
        path: path(2, "after"),
        original: Some(path(2, "before")),
    });
    refresh(&mut view, "cab");
    assert_eq!(view.next_read(2., true), Some(query.clone()));
    view.receive(11, &query, files(11));
    let Some(GitQuery::Compare(patch)) = view.next_read(2.1, true) else {
        panic!("expected selected diff")
    };
    assert_eq!(patch.path, Some(path(11, "after").key));
    assert_eq!(patch.original, Some(path(11, "before").key));
    assert!(view.review.listing.is_some());
    refresh(&mut view, "ca");
    assert_eq!(
        view.next_read(2., true),
        Some(GitQuery::Explore(Box::new(explore::Request::files(
            Comparison::commit(oid('c'))
        ))))
    );
}

#[test]
fn working_copy_keeps_the_file_when_staging_moves_it_to_another_group() {
    let mut view = at_history();
    view.switch(GitPageView::Changes);
    for (id, xy) in [(2, *b".M"), (3, *b"M.")] {
        let mut data = view.board.as_ref().unwrap().data.clone();
        data.files = ["first", "selected"]
            .map(|name| witty_protocol::GitFile {
                path: WireText::cut(name),
                xy: if name == "first" { *b".M" } else { xy },
                original: None,
                conflict: false,
            })
            .into();
        view.receive(id, &GitQuery::Refresh, GitAnswer::Snapshot(data));
        if id == 2 {
            view.choose(&GitQuery::File {
                row: 1,
                staged: false,
            });
        }
    }
    assert_eq!(
        view.selected(),
        Some(GitQuery::File {
            row: 1,
            staged: true
        })
    );
}

#[test]
fn file_history_rebinds_the_filter_to_the_current_status_row() {
    let mut view = at_history();
    let mut data = view.board.as_ref().unwrap().data.clone();
    let file = |name| witty_protocol::GitFile {
        path: WireText::cut(name),
        xy: *b".M",
        original: None,
        conflict: false,
    };
    data.files = [file("selected")].into();
    view.receive(4, &GitQuery::Refresh, GitAnswer::Snapshot(data.clone()));
    view.navigate(Intent::Trace {
        at: oid('a'),
        path: path(4, "selected"),
        follow: true,
    });
    let query = view.next_read(0., true).unwrap();
    // A history reply publishes its own path handle.
    view.receive(
        5,
        &query,
        GitAnswer::History(Box::new(history::Page {
            request: history::Request::trace(oid('a'), path(5, "selected"), true),
            ..history::Page::default()
        })),
    );
    data.files = [file("other"), file("selected")].into();
    view.receive(6, &GitQuery::Refresh, GitAnswer::Snapshot(data.clone()));
    let Some(GitQuery::History(new)) = view.next_read(1., true) else {
        panic!("expected file history")
    };
    assert_eq!(new.filter.path.unwrap().key, PathKey::status(6, 1, false));
    data.files = [file("other")].into();
    view.receive(7, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    assert_eq!(view.next_read(2., true), Some(GitQuery::Commit(0)));
}
