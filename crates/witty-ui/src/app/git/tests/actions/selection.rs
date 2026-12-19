//! Click actual rows, including both occurrences of a partially staged file.
use super::*;
use crate::{app::test_support::shapes, test_events};
use egui::{Key, Modifiers, PointerButton};
use witty_protocol::review::PathKey;

fn board() -> ClientApp {
    let mut app = ready();
    refresh(
        &mut app,
        3,
        &["plain", "src/one", "src/two", "test/three", "other"],
    );
    app
}

fn refresh(app: &mut ClientApp, generation: u64, names: &[&str]) {
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.pending = None;
    view.receive(generation, &GitQuery::Refresh, files(names));
    view.next_read(0., true);
    view.refresh_at = 90.;
    app.git.serial = generation;
    app.frame(FrameIn::idle());
    app.take_sent();
}

fn pick(app: &mut ClientApp, label: &str, staged: bool, mods: Modifiers) {
    let out = app.frame(FrameIn::idle().after(0.1));
    let pos = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .min_by(|a, b| {
            if staged {
                b.y.total_cmp(&a.y)
            } else {
                a.y.total_cmp(&b.y)
            }
        })
        .expect("file");
    app.frame(
        FrameIn::new(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::ModifiersChanged(mods),
        ])
        .after(0.04),
    );
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![test_events::button(
                pos,
                PointerButton::Primary,
                pressed,
                mods,
            )])
            .after(0.04),
        );
    }
    app.frame(FrameIn::new(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]).after(0.04));
}

fn batch(app: &ClientApp, kind: stage::Action, generation: u64, rows: &[u32]) {
    let (_, g, cmd) = action(app);
    assert_eq!(g, generation);
    let Command::Prepare(Request::Stage(request)) = cmd else {
        panic!("expected staging")
    };
    let stage::Request::Files { action, paths } = *request else {
        panic!("expected file selection")
    };
    assert_eq!(action, kind);
    assert_eq!(
        paths.iter().copied().collect::<Vec<_>>(),
        rows.iter()
            .map(|&r| PathKey::status(g, r, false))
            .collect::<Vec<_>>()
    );
}

#[test]
fn toggle_then_stage_uses_only_selected_rows_in_snapshot_order() {
    let mut app = board();
    pick(&mut app, "other", false, Modifiers::NONE);
    pick(&mut app, "two", false, Modifiers::COMMAND);
    pick(&mut app, "plain", false, Modifiers::COMMAND);
    pick(&mut app, "two", false, Modifiers::COMMAND);
    click(&mut app, "Stage (2)");
    batch(&app, stage::Action::Stage, 3, &[0, 4]);
}

#[test]
fn ranges_follow_tree_order_and_switching_panes_starts_a_new_selection() {
    let mut app = board();
    pick(&mut app, "one", false, Modifiers::NONE);
    pick(&mut app, "other", false, Modifiers::COMMAND);
    pick(&mut app, "plain", true, Modifiers::NONE);
    pick(&mut app, "two", true, Modifiers::SHIFT);
    click(&mut app, "Unstage (3)");
    batch(&app, stage::Action::Unstage, 3, &[0, 2, 3]);
}

#[test]
fn menu_keeps_the_selection_through_a_reordered_snapshot() {
    let mut app = board();
    pick(&mut app, "three", false, Modifiers::NONE);
    pick(&mut app, "two", false, Modifiers::COMMAND);
    refresh(
        &mut app,
        12,
        &["other", "test/three", "plain", "src/one", "src/two"],
    );
    let pos = text(&app.frame(FrameIn::idle()), "two").1.center();
    super::super::sidebar::point(&mut app, pos, PointerButton::Secondary);
    app.frame(FrameIn::idle());
    click(&mut app, "Stage 2 files");
    batch(&app, stage::Action::Stage, 12, &[1, 4]);
}

#[test]
fn select_all_in_a_focused_pane_excludes_folded_files() {
    let mut app = board();
    click(&mut app, "src");
    pick(&mut app, "three", false, Modifiers::NONE);
    app.frame(FrameIn::new(vec![
        test_events::press_with(Key::A, Modifiers::COMMAND),
        test_events::release(Key::A, Modifiers::COMMAND),
    ]));
    click(&mut app, "Stage (3)");
    batch(&app, stage::Action::Stage, 3, &[0, 3, 4]);
}

fn review(destructive: bool) -> Event {
    Event::Review(Box::new(Review {
        folder: WirePath::new("/repo").unwrap(),
        title: WireText::cut("Apply to index"),
        description: WireText::cut("src"),
        confirm: WireText::cut("Apply now"),
        destructive,
        watch: None,
    }))
}

#[test]
fn only_explicit_index_edits_skip_the_dialog() {
    use stage::{Action::*, Request::*, Selection};
    for kind in [Stage, Unstage, Discard, Delete] {
        for partial in [false, true] {
            if partial && kind == Delete {
                continue;
            }
            let mut app = ready();
            let req = if partial {
                Partial {
                    action: kind,
                    review: 77,
                    selection: Selection::Hunk(1),
                }
            } else {
                Files {
                    action: kind,
                    paths: [PathKey::status(2, 0, false)].into(),
                }
            };
            let msg = app
                .git
                .send_intent(super::super::super::write::Intent::Stage(req))
                .unwrap();
            let ClientMsg::GitAction { request, .. } = msg else {
                panic!()
            };
            event(&mut app, request, review(false));
            app.frame(FrameIn::idle());
            if matches!(kind, Discard | Delete) {
                assert_eq!(app.take_sent(), []);
                click(&mut app, "Apply now");
            }
            assert_eq!(action(&app), (request, 2, Command::Confirm(55)));
            app.frame(FrameIn::idle());
            assert_eq!(app.take_sent(), []);
        }
    }
}

#[test]
fn a_destructive_review_still_requires_an_explicit_decision() {
    let mut app = ready();
    let request = super::stage(&mut app);
    event(&mut app, request, review(true));
    app.frame(FrameIn::idle());
    assert_eq!(app.take_sent(), []);
    click(&mut app, "Apply now");
    assert_eq!(action(&app), (request, 2, Command::Confirm(55)));
}

#[test]
fn toggling_off_the_last_file_does_not_keep_it_in_the_next_batch() {
    let mut app = board();
    pick(&mut app, "plain", false, Modifiers::NONE);
    pick(&mut app, "plain", false, Modifiers::CTRL);
    pick(&mut app, "one", false, Modifiers::CTRL);
    pick(&mut app, "three", false, Modifiers::CTRL);
    click(&mut app, "Stage (2)");
    batch(&app, stage::Action::Stage, 3, &[1, 3]);
}

#[test]
fn folded_paths_leave_the_batch_and_reopening_does_not_add_them() {
    let mut app = board();
    pick(&mut app, "one", false, Modifiers::NONE);
    pick(&mut app, "plain", false, Modifiers::SHIFT);
    click(&mut app, "src");
    app.frame(FrameIn::idle());
    click(&mut app, "src");
    app.frame(FrameIn::idle());
    click(&mut app, "Stage (2)");
    batch(&app, stage::Action::Stage, 3, &[0, 3]);
}

#[test]
fn a_range_skips_conflicts_but_includes_untracked_files() {
    let mut app = ready();
    let GitAnswer::Snapshot(mut data) = files(&["conflict", "first", "new", "last"]) else {
        panic!()
    };
    data.files[0].conflict = true;
    data.files[0].xy = *b"UU";
    data.files[2].xy = *b"??";
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.pending = None;
    view.receive(3, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    view.next_read(0., true);
    app.git.serial = 3;
    app.frame(FrameIn::idle());
    pick(&mut app, "last", false, Modifiers::NONE);
    app.frame(FrameIn::new(vec![
        test_events::press_with(Key::A, Modifiers::COMMAND),
        test_events::release(Key::A, Modifiers::COMMAND),
    ]));
    click(&mut app, "Stage (3)");
    batch(&app, stage::Action::Stage, 3, &[1, 2, 3]);
}
