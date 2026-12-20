//! Open the real graph popup and hover a named ref, even when its sidebar row is visible.
use super::*;
use witty_protocol::write::rewrite;

fn hover(app: &mut ClientApp, label: &str) -> egui::FullOutput {
    let out = app.frame(FrameIn::idle());
    let anchor = text(&out, "New branch…").1;
    let row = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t)
                if t.galley.text() == label && (t.pos.x - anchor.left()).abs() < 4. =>
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing menu row {label}"));
    app.frame(FrameIn::new(vec![egui::Event::PointerMoved(row)]).after(0.05));
    app.frame(FrameIn::idle().after(0.4));
    app.frame(FrameIn::idle())
}

fn absent(out: &egui::FullOutput, label: &str) {
    assert!(
        !shapes(out)
            .iter()
            .any(|s| matches!(s,egui::Shape::Text(t) if t.galley.text()==label)),
        "{label}"
    );
}

#[test]
fn graph_lists_shared_refs_before_creation_and_targets_the_named_tag() {
    let mut app = board();
    menu(&mut app, "Older subject");
    let out = app.frame(FrameIn::idle());
    absent(&out, "Branches and tags");
    assert!(text(&out, "release").1.top() < text(&out, "New branch…").1.top());
    let sub = hover(&mut app, "release");
    for label in [
        "Show tag details…",
        "Merge into main…",
        "Delete tag…",
        "Copy tag name",
        "Push to 'origin'…",
    ] {
        text(&sub, label);
    }
    absent(&sub, "Rename branch…");
    click(&mut app, "Show tag details…");
    assert!(
        matches!(request(&app), Request::Manage(r) if matches!(*r,manage::Request::InspectTag(2)))
    );
}

#[test]
fn graph_omits_checkout_and_delete_on_current_branch() {
    let mut app = board();
    menu(&mut app, "Latest");
    let out = hover(&mut app, "main");
    for label in ["Rename branch…", "Copy branch name", "Push to 'origin'…"] {
        text(&out, label);
    }
    for label in [
        "Checkout",
        "Checkout as worktree…",
        "Delete branch…",
        "Reset main to here…",
    ] {
        absent(&out, label);
    }
    let copy = app.frame(FrameIn::new(vec![egui::Event::Copy]));
    assert!(
        copy.platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText("main".into()))
    );
}

#[test]
fn graph_checkout_and_fast_forward_bind_the_inactive_branch() {
    for command in ["Checkout", "Fast-forward to origin/topic…"] {
        let mut app = board();
        let view = app.git.views.get_mut(&TabId(9)).unwrap();
        view.board.as_mut().unwrap().data.references[5].name = WireText::cut("origin/topic");
        menu(&mut app, "Older subject");
        let sub = hover(&mut app, "topic");
        text(&sub, "Checkout as worktree…");
        text(&sub, "Delete branch…");
        click(&mut app, command);
        let Request::Manage(r) = request(&app) else {
            panic!()
        };
        assert!(matches!(
            (command, *r),
            ("Checkout", manage::Request::Switch(1))
                | (
                    "Fast-forward to origin/topic…",
                    manage::Request::FastForward {
                        local: 1,
                        remote: 5
                    }
                )
        ));
    }
}

#[test]
fn remote_branch_submenu_keeps_tracking_and_server_deletions_distinct() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    let data = &mut view.board.as_mut().unwrap().data;
    data.references[5].oid = data.head.clone();
    menu(&mut app, "Latest");
    let sub = hover(&mut app, "origin/incoming");
    text(&sub, "Track and switch…");
    text(&sub, "Delete remote branch…");
    click(&mut app, "Delete local tracking ref…");
    assert!(matches!(request(&app), Request::Manage(r) if matches!(*r,manage::Request::Delete(5))));
}

#[test]
fn quick_squash_inspects_the_parent_of_the_clicked_commit() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.board.as_mut().unwrap().data.commits[1].parents = [WireText::cut("c".repeat(40))].into();
    menu(&mut app, "Older subject");
    let sub = hover(&mut app, "Interactive rebase");
    for label in [
        "Reword…",
        "Edit…",
        "Squash into parent…",
        "Fixup into parent…",
        "Drop…",
    ] {
        text(&sub, label);
    }
    click(&mut app, "Squash into parent…");
    assert!(
        matches!(request(&app), Request::Rewrite(r) if matches!(*r,rewrite::Request::Inspect(ref at) if *at=="c".repeat(40)))
    );
}

#[test]
fn same_name_branch_and_tag_can_be_told_apart_before_opening() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.board.as_mut().unwrap().data.references[2].name = WireText::cut("topic");
    menu(&mut app, "Older subject");
    let out = app.frame(FrameIn::idle());
    text(&out, "topic (branch)");
    text(&out, "topic (tag)");
    hover(&mut app, "topic (tag)");
    click(&mut app, "Delete tag…");
    assert!(matches!(request(&app),Request::Manage(r) if matches!(*r,manage::Request::Delete(2))));
}

#[test]
fn copy_in_commit_menu_uses_the_clicked_id() {
    let mut app = board();
    menu(&mut app, "Older subject");
    let out = app.frame(FrameIn::new(vec![egui::Event::Copy]));
    assert!(
        out.platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText("b".repeat(40)))
    );
}
