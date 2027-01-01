//! Exercise row-specific actions through the real sidebar, graph and write dispatcher.
//! The `references` tests open the branch and tag submenus on history rows.
//! The `comparison` tests exercise actions on two selected commits.
mod comparison;
mod references;
use super::*;
use witty_protocol::{
    GitRefKind, GitReference,
    write::{Command, Request, extensions, integration, manage, recovery, remote},
};

pub(super) fn board() -> ClientApp {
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

pub(super) fn menu(app: &mut ClientApp, row: &str) {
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
    text(&out, "Pull from origin/main…");
    assert!(
        !shapes(&out)
            .iter()
            .any(|s| matches!(s,egui::Shape::Text(t) if t.galley.text()=="Delete branch…"))
    );
}

#[test]
fn history_toolbar_keeps_transport_visible_and_combines_commands_in_more() {
    let mut app = board();
    let out = app.frame(FrameIn::idle());
    for label in ["Fetch", "Pull", "Push"] {
        text(&out, label);
    }
    for s in shapes(&out) {
        if let egui::Shape::Text(t) = s {
            assert!(!matches!(
                t.galley.text(),
                "Tools" | "Stash" | "Stash…" | "Manage" | "Integrate" | "Remote" | "Commit (0)…"
            ));
        }
    }
    click(&mut app, "More");
    let menu = app.frame(FrameIn::idle());
    for title in [
        "Open Folder…",
        "Git LFS…",
        "Repository settings…",
        "Copy Path",
    ] {
        text(&menu, title);
    }
    click(&mut app, "Export patch…");
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    text(&out, "Review export");
    assert!(
        !shapes(&out)
            .into_iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Open Folder…"))
    );
}

#[test]
fn the_more_menu_reopens_at_its_top() {
    let mut app = board();
    let short = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 260.));
    let first = "Open Folder…";
    let mut settle = |events: Vec<egui::Event>| {
        app.frame(FrameIn::new(events).after(0.05).screen(short));
        let idle = || FrameIn::idle().after(0.05).screen(short);
        let out = (0..40).map(|_| app.frame(idle())).last().expect("a frame");
        (out, toolbar_center(&app, "More"))
    };
    let draws = |out: &egui::FullOutput| {
        let has = |s: &&egui::Shape| matches!(s, egui::Shape::Text(t) if t.galley.text() == first);
        shapes(out).iter().any(has)
    };
    for opening in 0..2 {
        let more = settle(Vec::new()).1.expect("the More button");
        let (out, _) = settle(crate::test_events::click_at(more));
        assert!(draws(&out), "opening {opening}: {first:?} is out of view");
        let at = text(&out, first).1.center();
        settle(crate::test_events::page_down(at));
        let (out, _) = settle(crate::test_events::page_down(at));
        assert!(!draws(&out), "the wheel scrolled {first:?} away");
        settle(crate::test_events::click_at(more));
    }
}

#[test]
fn inspector_keeps_the_graph_and_follows_the_selected_commit() {
    use witty_protocol::review::explore::Request as Read;
    let mut app = board();
    click(&mut app, "Changes");
    app.frame(FrameIn::idle());
    assert!(
        matches!(read_sent(&app).1,GitQuery::Explore(q) if matches!(*q, Read::Files {ref range,..} if range.to.starts_with('a')))
    );
    click(&mut app, "File Tree");
    app.frame(FrameIn::idle());
    assert!(
        matches!(read_sent(&app).1,GitQuery::Explore(q) if matches!(*q, Read::Tree {ref at,..} if at.starts_with('a')))
    );
    click(&mut app, "Older subject");
    app.frame(FrameIn::idle());
    assert!(
        matches!(read_sent(&app).1,GitQuery::Explore(q) if matches!(*q, Read::Tree {ref at,..} if at.starts_with('b')))
    );
    click(&mut app, "Commit");
    app.frame(FrameIn::idle());
    assert_eq!(read_sent(&app).1, GitQuery::Commit(1));
}

#[test]
fn commit_displays_fuller_header_and_linked_parents() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    let oid = "a".repeat(40);
    view.board.as_mut().unwrap().data.commits[0].parents = [WireText::cut("b".repeat(40))].into();
    view.preview = Some(super::super::super::diff::Patch::new(
        format!(
            "commit {oid}\nAuthor:     Ada\nAuthorDate: 2026-01-01\nCommit:     Lin\nCommitDate: 2026-01-02\n\n    Latest\n    \n    Message body\n---\n file | 1 +\n 1 file changed, 1 insertion(+)\n\ndiff --git a/file b/file\n"
        ),
        false,
    ));
    let out = app.frame(FrameIn::idle());
    text(&out, "Committer");
    text(&out, "Message body");
    let below = text(&out, "Committer").1.bottom();
    let pos = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.pos.y > below && t.galley.text() == "bbbbbbbb" => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .expect("linked parent");
    point(&mut app, pos, PointerButton::Primary);
    app.frame(FrameIn::idle());
    assert_eq!(read_sent(&app).1, GitQuery::Commit(1));
}

#[test]
fn selecting_a_changed_file_keeps_its_siblings_beside_the_patch() {
    use witty_protocol::review::{
        Comparison, NamedPath, PathKey,
        explore::{Change, Files, Page},
    };
    let mut app = board();
    click(&mut app, "Changes");
    app.frame(FrameIn::idle());
    let (request, _) = read_sent(&app);
    let change = |index, name: &str| Change {
        status: b'M',
        before: 0o100_644,
        after: 0o100_644,
        path: NamedPath {
            label: WireText::cut(name),
            key: PathKey { request, index },
        },
        original: None,
    };
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.unwrap(),
        tab: TabId(9),
        request,
        answer: GitAnswer::Explore(Box::new(Page::Files(Files {
            range: Comparison::commit(WireText::cut("a".repeat(40))),
            changes: [change(0, "src/one"), change(1, "src/two")].into(),
            base: None,
            page: 0,
            more: false,
            incomplete: false,
        }))),
    });
    app.frame(FrameIn::idle());
    click(&mut app, "two");
    let out = app.frame(FrameIn::idle());
    text(&out, "one");
    assert!(
        matches!(read_sent(&app).1,GitQuery::Compare(q) if q.path==Some(PathKey{request,index:1}))
    );
}

#[test]
fn remote_row_opens_fetch_preferences() {
    let mut app = board();
    click(&mut app, "Remotes");
    menu(&mut app, "origin");
    click(&mut app, "Fetch preferences…");
    assert!(matches!(request(&app),Request::Remote(r) if matches!(*r,remote::Request::Inspect)));
}

#[test]
fn inspect_commit_menu_explicitly_leaves_the_tree() {
    let mut app = board();
    click(&mut app, "File Tree");
    app.frame(FrameIn::idle());
    menu(&mut app, "Older subject");
    click(&mut app, "Inspect commit");
    app.frame(FrameIn::idle());
    assert_eq!(read_sent(&app).1, GitQuery::Commit(1));
}

#[test]
fn empty_groups_keep_their_menus_without_an_arrow_or_placeholder() {
    let mut app = review();
    click(&mut app, "Stashes");
    let out = app.frame(FrameIn::idle());
    let heading = text(&out, "Worktrees").1;
    let arrow = |name| {
        let y = text(&out, name).1.center().y;
        shapes(&out).into_iter().any(|shape| {
            matches!(shape, egui::Shape::Path(p) if p.points.len() == 3
                && p.points.iter().all(|v| (v.y - y).abs() < 6. && v.x < heading.left() - 21.))
        })
    };
    assert!(arrow("Worktrees"));
    for label in ["Stashes", "Tags", "Remotes", "Submodules"] {
        assert!(!arrow(label), "{label} is empty");
        assert!((text(&out, label).1.left() - heading.left()).abs() < 1.);
    }
    assert!(
        !shapes(&out)
            .into_iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().trim() == "None"))
    );
    menu(&mut app, "Stashes");
    text(&app.frame(FrameIn::idle()), "Stash changes…");
}

#[test]
fn sidebar_uses_the_same_columns_for_peers_folders_and_plain_rows() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    let mut data = view.board.take().unwrap().data;
    data.references
        .try_push(GitReference {
            kind: GitRefKind::Branch,
            name: WireText::cut("dev/nested/topic"),
            oid: Some(WireText::cut("b".repeat(40))),
        })
        .unwrap();
    view.receive(6, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    app.frame(FrameIn::idle());
    for group in ["Remotes", "dev", "Tags", "Stashes"] {
        click(&mut app, group);
    }
    let out = app.frame(FrameIn::idle());
    let x = |label| text(&out, label).1.left();
    assert!((x("Worktrees") - x("Working Copy")).abs() < 1.);
    let child = x("linked");
    for label in ["topic", "dev", "origin", "release", "stash@{0}"] {
        assert!((x(label) - child).abs() < 1., "{label}");
    }
    let step = child - x("Worktrees");
    check_sidebar_icons(&out, app.chrome.dim);
    for label in ["nested", "incoming"] {
        assert!((x(label) - child - step).abs() < 1., "{label}");
    }
}

fn check_sidebar_icons(out: &egui::FullOutput, dim: egui::Color32) {
    use egui::{Rect, Shape};
    let painted = shapes(out);
    let y = |label| text(out, label).1.center().y;
    let branch_y = painted
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(t) if t.galley.text() == "main" && t.pos.y > y("Branches") => {
                Some(t.pos.y + t.galley.size().y / 2.)
            }
            _ => None,
        })
        .expect("current branch");
    let folder_x = |label| {
        painted
            .iter()
            .find_map(|shape| match shape {
                Shape::Path(p) if p.points.len() == 7 && (p.points[0].y - y(label)).abs() < 7. => {
                    Some(Rect::from_points(&p.points).center().x)
                }
                _ => None,
            })
            .expect("folder outline")
    };
    let icon = folder_x("linked");
    assert!((folder_x("dev") - icon).abs() < 1.);
    for cy in [branch_y, y("topic")] {
        let mut nodes = Rect::NOTHING;
        for shape in &painted {
            if let Shape::Circle(c) = shape
                && (c.center.y - cy).abs() < 7.
                && c.center.x < icon + 12.
            {
                nodes = nodes.union(Rect::from_center_size(
                    c.center,
                    egui::Vec2::splat(2. * c.radius),
                ));
            }
        }
        assert!(
            (nodes.center().x - icon).abs() < 1. && (nodes.left() - (icon - 7.)).abs() < 0.5,
            "branch nodes {nodes:?}, worktree {icon}"
        );
    }
    for cy in [branch_y, y("dev"), y("origin")] {
        let marker = painted
            .iter()
            .find_map(|shape| match shape {
                Shape::Path(p)
                    if p.points.len() == 3
                        && p.points
                            .iter()
                            .all(|pt| (pt.y - cy).abs() < 6. && pt.x < icon - 7.) =>
                {
                    Some(p)
                }
                _ => None,
            })
            .expect("check or disclosure arrow");
        let bounds = Rect::from_points(&marker.points);
        assert!(
            icon - bounds.right() >= 13.,
            "crowded marker {bounds:?} beside {icon}"
        );
        assert!(bounds.width() <= 8. && bounds.height() <= 6.);
        assert!(marker.stroke.width <= 1.2);
        assert_eq!(marker.stroke.color, egui::epaint::ColorMode::Solid(dim));
    }
}

#[test]
fn polished_inspector_separates_refs_and_opens_the_change_summary() {
    use crate::app::test_support::button;
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.board.as_mut().unwrap().data.commits[0].refs =
        WireText::cut("HEAD, topic,with-comma, tag: v1");
    view.preview = Some(super::super::super::diff::Patch::new(
        format!(
            "commit {}\nAuthor: Ada\nAuthorDate: 2026-01-01\nCommit: Ada\nCommitDate: 2026-01-01\n\n    Latest\n    \n    Message body\n---\n file | 1 +\n 1 file changed, 1 insertion(+)\n\ndiff --git a/file b/file\n",
            "a".repeat(40)
        ),
        false,
    ));
    let out = app.frame(FrameIn::idle());
    let tab = button(&out, "Commit");
    assert!(tab.height() >= 28. && tab.right() < button(&out, "Changes").left());
    let chip = |name: &str| {
        shapes(&out)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.pos.y > tab.bottom() && t.galley.text() == name => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            })
            .unwrap()
    };
    assert!(chip("HEAD").right() < chip("topic,with-comma").left());
    assert!(chip("topic,with-comma").right() < chip("v1").left());
    assert!(chip("Message body").top() > chip("Latest").bottom());
    assert!(chip("Ada").top() < chip("Message body").top());
    text(&out, "Copy patch");
    click(&mut app, "1 file changed");
    app.frame(FrameIn::idle());
    assert!(matches!(read_sent(&app).1, GitQuery::Explore(_)));
}

#[test]
fn commit_bar_meets_the_inspector_edges_with_and_without_the_patch() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.compact_patch = true;
    view.preview = Some(super::super::super::diff::Patch::new(
        format!(
            "commit {}\nAuthor: Ada\nAuthorDate: 2026-01-01\nCommit: Ada\nCommitDate: 2026-01-01\n\n    Latest\n---\n file | 1 +\n 1 file changed, 1 insertion(+)\n\ndiff --git a/file b/file\n",
            "a".repeat(40)
        ),
        false,
    ));
    for raw in [false, true] {
        if raw {
            click(&mut app, "Full patch");
        }
        for width in [420., 1200.] {
            let frame = || FrameIn::idle().screen(window(width, 800.));
            // Let the bottom panel settle at its wrapped or single-row height.
            app.frame(frame());
            let out = app.frame(frame());
            let panel = |label: &str, fill| {
                let inside = text(&out, label).1;
                shapes(&out)
                    .into_iter()
                    .find_map(|s| match s {
                        egui::Shape::Rect(r) if r.fill == fill && r.rect.contains_rect(inside) => {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing panel around {label}"))
            };
            let tabs = panel("File Tree", app.chrome.well);
            let bar = panel("Copy patch", app.chrome.git_panel);
            let content = text(&out, if raw { "Unified" } else { "Author" }).1;
            assert!(content.left() > bar.left() && content.bottom() < bar.top());
            assert!((bar.left() - tabs.left()).abs() < 1., "{bar:?} {tabs:?}");
            assert!((bar.right() - tabs.right()).abs() < 1., "{bar:?} {tabs:?}");
            assert!(
                (bar.bottom() - app.ctx.content_rect().bottom()).abs() < 1.,
                "{bar:?}"
            );
            assert!(bar.contains_rect(text(&out, "1 file changed").1));
        }
    }
}
