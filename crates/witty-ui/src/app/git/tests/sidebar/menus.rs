//! Exercise row-specific actions through the real sidebar, graph and write dispatcher.
use super::*;
use witty_protocol::{
    GitRefKind, GitReference,
    write::{Command, Request, extensions, integration, manage, recovery, remote},
};

fn board() -> ClientApp {
    let mut app = review();
    let view = app.git.views.get_mut(&TabId(9)).expect("tab");
    let mut data = view.board.take().expect("board").data;
    let id = |ch: char| WireText::cut(ch.to_string().repeat(40));
    let reference = |kind, name: &str, ch| GitReference {
        kind,
        name: WireText::cut(name),
        oid: Some(id(ch)),
    };
    data.head = Some(id('a'));
    data.worktrees[0].branch = WireText::cut("main");
    data.references = [
        reference(GitRefKind::Branch, "main", 'a'),
        reference(GitRefKind::Branch, "topic", 'b'),
        reference(GitRefKind::Tag, "release", 'b'),
        reference(GitRefKind::Stash, "stash@{0}", 'c'),
        GitReference {
            kind: GitRefKind::Remote,
            name: WireText::cut("origin"),
            oid: None,
        },
        reference(GitRefKind::RemoteBranch, "origin/incoming", 'd'),
    ]
    .into();
    data.submodules = [path("/repo/module")].into();
    data.commits = [
        GitCommit {
            oid: id('a'),
            subject: WireText::cut("Latest"),
            ..GitCommit::default()
        },
        GitCommit {
            oid: id('b'),
            subject: WireText::cut("Older subject"),
            ..GitCommit::default()
        },
    ]
    .into();
    view.pending = None;
    view.receive(5, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    view.switch(GitPageView::History);
    view.choose(&GitQuery::Commit(0));
    view.next_read(0., true);
    view.refresh_at = 60.;
    app.git.serial = 5;
    app.frame(FrameIn::idle());
    app.take_sent();
    app
}

fn menu(app: &mut ClientApp, row: &str) {
    let pos = text(&app.frame(FrameIn::idle()), row).1.center();
    point(app, pos, PointerButton::Secondary);
    app.frame(FrameIn::idle());
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitAction { .. }))
    );
}
fn request(app: &ClientApp) -> Request {
    let mut actions = app.take_sent().into_iter().filter_map(|msg| match msg {
        ClientMsg::GitAction {
            generation: 5,
            command,
            ..
        } => Some(*command),
        _ => None,
    });
    let Some(Command::Prepare(request)) = actions.next() else {
        panic!("expected one review for the current board")
    };
    assert!(actions.next().is_none());
    request
}

#[test]
fn branch_deletion_targets_only_the_clicked_inactive_branch() {
    let mut app = board();
    menu(&mut app, "topic");
    click(&mut app, "Delete branch…");
    assert!(matches!(request(&app),Request::Manage(r) if matches!(*r,manage::Request::Delete(1))));
}

#[test]
fn graph_and_sidebar_rebase_and_merge_use_the_clicked_revision() {
    for (row, command, mode) in [
        ("topic", "Rebase main onto this…", integration::Mode::Rebase),
        (
            "Older subject",
            "Merge into main…",
            integration::Mode::Merge,
        ),
        (
            "Older subject",
            "Cherry-pick…",
            integration::Mode::CherryPick,
        ),
        ("Older subject", "Revert commit…", integration::Mode::Revert),
    ] {
        let mut app = board();
        menu(&mut app, row);
        click(&mut app, command);
        let Request::Integration(r) = request(&app) else {
            panic!()
        };
        assert!(
            matches!(*r,integration::Request::Start{mode:m,targets,mainline:None} if m==mode && targets.len()==1 && targets[0]=="b".repeat(40))
        );
    }
}
#[test]
fn reset_dialog_uses_the_right_clicked_commit_without_changing_selection() {
    let mut app = board();
    menu(&mut app, "Older subject");
    click(&mut app, "Reset main to here…");
    app.frame(FrameIn::idle());
    click(&mut app, "Review reset");
    assert!(
        matches!(request(&app),Request::Recovery(r) if matches!(*r,recovery::Request::Reset{ref at,mode:recovery::Mode::Mixed} if *at=="b".repeat(40)))
    );
    let view = app.git.views.get(&TabId(9)).expect("tab");
    assert_eq!(
        view.review.here.commit.as_deref(),
        Some("a".repeat(40).as_str())
    );
}

#[test]
fn sidebar_actions_use_snapshot_rows_and_distinguish_remote_and_local_deletion() {
    for (section, row, command) in [
        ("Tags", "release", "Delete tag…"),
        ("Stashes", "stash@{0}", "Drop stash…"),
        ("Submodules", "module", "Update submodule…"),
        ("Remotes", "incoming", "Delete local tracking ref…"),
        ("Remotes", "incoming", "Delete remote branch…"),
        ("", "linked", "Remove worktree…"),
    ] {
        let mut app = board();
        if !section.is_empty() {
            click(&mut app, section);
        }
        menu(&mut app, row);
        click(&mut app, command);
        match request(&app) {
            Request::Manage(r) => assert!(matches!(
                (row, *r),
                ("release", manage::Request::Delete(2))
                    | (
                        "stash@{0}",
                        manage::Request::Stash {
                            row: 3,
                            action: manage::Stash::Drop
                        }
                    )
                    | ("incoming", manage::Request::Delete(5))
                    | (
                        "linked",
                        manage::Request::Tree {
                            row: 1,
                            action: manage::Tree::Remove
                        }
                    )
            )),
            Request::Extensions(r) => assert!(matches!(
                *r,
                extensions::Request::Submodule(0, extensions::Module::Update)
            )),
            Request::Remote(r) => assert!(
                matches!(*r,remote::Request::Push{mode:remote::Mode::Delete,ref name,ref destination,..} if name=="origin" && destination=="incoming")
            ),
            _ => panic!("unexpected request"),
        }
    }
}

#[test]
fn group_menus_create_from_the_sidebar_without_expanding_the_list() {
    for (group, command, heading) in [
        ("Branches", "New branch…", "New branch"),
        ("Worktrees", "New worktree…", "New worktree"),
        ("Tags", "New tag…", "New tag"),
        ("Stashes", "Stash changes…", "Stash changes"),
    ] {
        let mut app = board();
        menu(&mut app, group);
        click(&mut app, command);
        app.frame(FrameIn::idle());
        text(&app.frame(FrameIn::idle()), heading);
        assert!(
            !app.take_sent()
                .iter()
                .any(|m| matches!(m, ClientMsg::GitAction { .. }))
        );
    }
}

#[test]
fn a_checked_out_branch_has_no_delete_command() {
    let mut app = board();
    let out = app.frame(FrameIn::idle());
    let below = text(&out, "Branches").1.bottom();
    let pos = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "main" && t.pos.y > below => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .expect("main under Branches");
    point(&mut app, pos, PointerButton::Secondary);
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    text(&out, "Rename branch…");
    assert!(
        !shapes(&out)
            .iter()
            .any(|s| matches!(s,egui::Shape::Text(t) if t.galley.text()=="Delete branch…"))
    );
}

#[test]
fn history_toolbar_is_for_transport_and_tools() {
    let mut app = board();
    let out = app.frame(FrameIn::idle());
    for label in ["Fetch", "Pull", "Push", "Tools"] {
        text(&out, label);
    }
    for s in shapes(&out) {
        if let egui::Shape::Text(t) = s {
            assert!(!matches!(
                t.galley.text(),
                "Stash" | "Stash…" | "Manage" | "Integrate" | "Remote" | "Commit (0)…"
            ));
        }
    }
}
