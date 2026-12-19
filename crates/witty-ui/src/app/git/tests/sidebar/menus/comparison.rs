//! Exercise two-commit selection through the graph, inspector and context menu.
use super::*;

#[test]
fn comparing_two_graph_rows_shows_both_revisions_and_can_reverse_the_list() {
    use witty_protocol::review::explore::Request as Read;
    let mut app = board();
    let pos = text(&app.frame(FrameIn::idle().after(0.1)), "Older subject")
        .1
        .center();
    let mods = Modifiers::COMMAND;
    app.frame(
        FrameIn::new(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::ModifiersChanged(mods),
        ])
        .after(0.04),
    );
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![crate::test_events::button(
                pos,
                PointerButton::Primary,
                pressed,
                mods,
            )])
            .after(0.04),
        );
    }
    app.frame(FrameIn::new(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]).after(0.04));
    let out = app.frame(FrameIn::idle());
    let check = |app: &ClientApp, from: char, to: char| {
        let GitQuery::Explore(q) = read_sent(app).1 else {
            panic!("expected changed files")
        };
        let Read::Files { range, .. } = *q else {
            panic!()
        };
        assert!(range.from.unwrap().starts_with(from));
        assert!(range.to.starts_with(to));
    };
    check(&app, 'b', 'a');
    text(&out, "From");
    text(&out, "To");
    click(&mut app, "Swap");
    app.frame(FrameIn::idle());
    check(&app, 'a', 'b');
    menu(&mut app, "Latest");
    let out = app.frame(FrameIn::idle());
    for label in [
        "Copy both commit IDs",
        "Save commit range as patch…",
        "Cherry-pick…",
        "Drop…",
    ] {
        text(&out, label);
    }
    click(&mut app, "Reverse comparison");
    app.frame(FrameIn::idle());
    check(&app, 'b', 'a');
}

#[test]
fn cherry_pick_range_follows_parents_skips_other_lanes_and_excludes_the_base() {
    let commit = |s: &str, parent: &str| GitCommit {
        oid: WireText::cut(s),
        parents: [WireText::cut(parent)].into(),
        ..GitCommit::default()
    };
    let rows = [
        commit("tip", "middle"),
        commit("side", "base"),
        commit("middle", "base"),
        commit("base", "root"),
    ];
    let range =
        super::super::super::super::context::sequence(&rows, &rows[3].oid, &rows[0].oid).unwrap();
    assert_eq!(range, [rows[2].oid.clone(), rows[0].oid.clone()]);
    assert!(
        super::super::super::super::context::sequence(&rows, &rows[1].oid, &rows[0].oid).is_none()
    );
}

#[test]
fn copy_and_replay_both_selected_commits_in_review_order() {
    let mut app = board();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    let rows = &view.board.as_ref().unwrap().data.commits;
    let from = rows[1].oid.clone();
    let to = rows[0].oid.clone();
    click(&mut app, "Older subject");
    let pos = text(&app.frame(FrameIn::idle()), "Latest").1.center();
    let mods = Modifiers::COMMAND;
    app.frame(
        FrameIn::new(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::ModifiersChanged(mods),
        ])
        .after(0.04),
    );
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![crate::test_events::button(
                pos,
                PointerButton::Primary,
                pressed,
                mods,
            )])
            .after(0.04),
        );
    }
    let out = app.frame(FrameIn::new(vec![egui::Event::Copy]));
    assert!(
        out.platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(format!("{from}\n{to}")))
    );
    menu(&mut app, "Latest");
    click(&mut app, "Cherry-pick…");
    app.frame(FrameIn::idle());
    click(&mut app, "Review Cherry-pick…");
    let Request::Integration(r) = request(&app) else {
        panic!()
    };
    assert!(
        matches!(*r,integration::Request::Start{mode:integration::Mode::CherryPick,ref targets,..} if **targets == [from,to])
    );
}

#[test]
fn patch_export_uses_the_right_clicked_commit_even_when_another_is_selected() {
    let mut app = board();
    menu(&mut app, "Older subject");
    click(&mut app, "Save commit as patch…");
    let out = app.frame(FrameIn::idle());
    text(&out, &"b".repeat(40));
}
