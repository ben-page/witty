//! The tab bar's pointer through the window's own frames (see
//! `test_support`'s `frame`): a tab dragged and dropped moves, a release
//! off the bar cancels, outside the window offers the tab to the other
//! windows, and a middle click closes the tab. The wheel over the bar is in
//! `wheel`.

use egui::PointerButton::{Primary, Secondary};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use witty_protocol::{ClientMsg, CloseTarget, TabId};

use super::ClientApp;
use super::test_support::{FrameIn, tabs, term, term_view};
use crate::test_events::{button, primary};

mod wheel;

/// The time between two frames of a drag (a 60 Hz display).
const STEP: f64 = 1.0 / 60.0;

/// A window showing two one-terminal tabs (tab 1 with terminal 1, tab 2
/// with terminal 2), tab 1 active, after the frames that lay out the bar;
/// what those frames sent is taken.
pub(super) fn two_tabs() -> ClientApp {
    with_tabs(&[(1, 1), (2, 2)])
}

/// A window showing `list`'s tabs (`(tab, terminal)`), the first active,
/// settled.
pub(super) fn with_tabs(list: &[(u64, u64)]) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(tabs(list, 0));
    for &(_, t) in list {
        app.add_term(term(t), term_view(80, 24, 0, 0));
    }
    for _ in 0..2 {
        app.frame(FrameIn::idle());
    }
    app.take_sent();
    app
}

/// Where tab `i` was drawn in the last frame.
fn tab_rect(app: &ClientApp, i: usize) -> Rect {
    app.windows.tab_rects()[i]
}

/// One drag frame, [`STEP`] after the last.
fn step(app: &mut ClientApp, events: Vec<Event>) {
    app.frame(FrameIn::new(events).after(STEP));
}

/// Presses the buttons on tab `from` before moving. A press after
/// movement would cancel the drag as a lost release.
fn drag_to(app: &mut ClientApp, from: usize, to: Pos2, buttons: &[PointerButton]) {
    let at = tab_rect(app, from).center();
    step(app, vec![Event::PointerMoved(at)]);
    for &which in buttons {
        step(app, vec![button(at, which, true, Modifiers::NONE)]);
    }
    step(app, vec![Event::PointerMoved(at + vec2(10.0, 0.0))]);
    step(app, vec![Event::PointerMoved(to)]);
    step(app, Vec::new());
}

/// Presses tab `from` and drags it to `to`, then releases it there.
fn drag(app: &mut ClientApp, from: usize, to: Pos2) {
    drag_to(app, from, to, &[Primary]);
    assert!(
        egui::DragAndDrop::has_any_payload(&app.ctx),
        "the drag of tab {from} started"
    );
    step(app, vec![primary(to, false)]);
    step(app, Vec::new());
}

/// The tab-moving messages among `sent`: moves, drops outside, closes.
fn tab_msgs(sent: Vec<ClientMsg>) -> Vec<ClientMsg> {
    sent.into_iter()
        .filter(|m| {
            matches!(
                m,
                ClientMsg::MoveTab { .. }
                    | ClientMsg::DropTabOutside { .. }
                    | ClientMsg::CloseUnlessRunning(_)
            )
        })
        .collect()
}

#[test]
fn a_tab_dropped_past_the_other_moves_after_it() {
    let mut app = two_tabs();
    let r = tab_rect(&app, 1);
    let back = r.right_center() - vec2(r.width() / 4.0, 0.0);
    drag(&mut app, 0, back);
    assert_eq!(
        tab_msgs(app.take_sent()),
        [ClientMsg::MoveTab {
            tab: TabId::from(1),
            to: 1
        }]
    );
}

#[test]
fn dragging_with_secondary_alone_does_not_preview_or_move_a_tab() {
    let mut app = two_tabs();
    let to = tab_rect(&app, 0).left_center() + vec2(5.0, 0.0);
    drag_to(&mut app, 1, to, &[Secondary]);
    let preview = egui::DragAndDrop::has_any_payload(&app.ctx);
    step(
        &mut app,
        vec![button(to, Secondary, false, Modifiers::NONE)],
    );
    assert_eq!(tab_msgs(app.take_sent()), []);
    assert!(!preview);
}

/// Both buttons were pressed before the drag started. The first release
/// ends the drag, even if the other release arrives in the same frame.
fn check_drop(first: PointerButton, second: PointerButton, outside: bool, together: bool) {
    let mut app = two_tabs();
    let tab = TabId::from(2);
    let on_bar = tab_rect(&app, 0).left_center() + vec2(5.0, 0.0);
    let off_window = pos2(-50.0, 300.0);
    let (to, later, expected) = if outside {
        (off_window, on_bar, ClientMsg::DropTabOutside { tab })
    } else {
        (on_bar, off_window, ClientMsg::MoveTab { tab, to: 0 })
    };
    drag_to(&mut app, 1, to, &[Primary, Secondary]);
    assert!(egui::DragAndDrop::has_any_payload(&app.ctx));
    // The later release in a batch must not redirect the first one.
    let mut events = vec![button(to, first, false, Modifiers::NONE)];
    if together {
        events.push(button(later, second, false, Modifiers::NONE));
    }
    step(&mut app, events);
    assert_eq!(app.ctx.input(|i| i.pointer.button_down(second)), !together);
    let sent = tab_msgs(app.take_sent());
    if first == Primary {
        assert_eq!(sent, [expected]);
    } else {
        assert_eq!(sent, []);
    }
    assert!(!egui::DragAndDrop::has_any_payload(&app.ctx));
    if !together {
        step(&mut app, vec![button(to, second, false, Modifiers::NONE)]);
        assert_eq!(tab_msgs(app.take_sent()), []);
    }
}

#[test]
fn releasing_secondary_first_cancels_a_tab_drag() {
    for outside in [false, true] {
        for together in [false, true] {
            check_drop(Secondary, Primary, outside, together);
        }
    }
}

#[test]
fn releasing_primary_first_drops_once_even_while_secondary_is_down() {
    for outside in [false, true] {
        for together in [false, true] {
            check_drop(Primary, Secondary, outside, together);
        }
    }
}

#[test]
fn a_tab_released_off_the_bar_inside_the_window_stays() {
    let mut app = two_tabs();
    // In the panes, well below the bar.
    let (grid, _) = app.pane_rects(term(1));
    drag(&mut app, 0, grid.center());
    assert_eq!(tab_msgs(app.take_sent()), []);
}

#[test]
fn a_tab_released_outside_the_window_is_offered_to_the_others() {
    let mut app = two_tabs();
    drag(&mut app, 1, pos2(-50.0, 300.0));
    assert_eq!(
        tab_msgs(app.take_sent()),
        [ClientMsg::DropTabOutside {
            tab: TabId::from(2)
        }]
    );
}

#[test]
fn a_tab_dropped_on_its_own_slot_moves_nowhere() {
    let mut app = two_tabs();
    let r = tab_rect(&app, 0);
    let front = r.left_center() + vec2(r.width() / 4.0, 0.0);
    drag(&mut app, 0, front);
    assert_eq!(tab_msgs(app.take_sent()), []);
}

/// A middle click on tab `i`: the press in one frame, the release in the
/// next.
fn middle_click(app: &mut ClientApp, i: usize) {
    let at = tab_rect(app, i).center();
    step(app, vec![Event::PointerMoved(at)]);
    let middle = |pressed| button(at, PointerButton::Middle, pressed, Modifiers::NONE);
    step(app, vec![middle(true)]);
    step(app, vec![middle(false)]);
}

#[test]
fn a_middle_click_closes_the_tab() {
    let mut app = two_tabs();
    middle_click(&mut app, 1);
    assert_eq!(
        tab_msgs(app.take_sent()),
        [ClientMsg::CloseUnlessRunning(CloseTarget::Tabs(
            [TabId::from(2)].into()
        ))]
    );
}

#[test]
fn a_middle_click_on_the_only_tab_closes_it() {
    // No question here: the server asks if a program is running, else it
    // ends the workspace with its last tab.
    let mut app = with_tabs(&[(1, 1)]);
    middle_click(&mut app, 0);
    assert_eq!(
        tab_msgs(app.take_sent()),
        [ClientMsg::CloseUnlessRunning(CloseTarget::Tabs(
            [TabId::from(1)].into()
        ))]
    );
    assert!(!app.dialog.is_open());
}

/// #503: in the first frame after a dialog closes egui still finds the
/// dialog's layer over the bar; a press there reaches the tab under it.
#[test]
fn a_tab_pressed_in_the_first_frame_after_a_dialog_closes_is_selected() {
    for by_button in [false, true] {
        let mut app = two_tabs();
        let at = tab_rect(&app, 1).center();
        app.close_a_dialog_over(at, by_button);
        step(&mut app, vec![primary(at, true)]);
        step(&mut app, vec![primary(at, false)]);
        let sent = app.take_sent();
        assert!(
            sent.contains(&ClientMsg::SelectTab {
                tab: TabId::from(2)
            }),
            "closed by its button: {by_button}: {sent:?}"
        );
    }
}

/// The rects of the drop-downs open last frame (the foreground areas).
fn drop_downs(app: &ClientApp) -> Vec<Rect> {
    app.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| m.area_rect(l.id))
            .collect()
    })
}

#[test]
fn the_tab_bars_drop_downs_stay_inside_the_window_at_the_bottom() {
    use super::test_support::text;
    let mut app = two_tabs();
    let settings = app.settings.get_mut();
    settings.tabs.position = witty_config::TabPosition::Bottom;
    settings.menus.position = witty_config::MenuPosition::Bottom;
    settings.workspaces.window_mode = witty_config::WindowMode::Switcher;
    let mut ws = app.mirror.workspace().cloned().expect("a workspace");
    ws.name = witty_protocol::WireName::cut("main");
    app.show(ws);
    let mut out = app.frame(FrameIn::idle());
    for _ in 0..3 {
        out = app.frame(FrameIn::idle());
    }
    let window = app.ctx.content_rect();
    // The tab bar's row: its tabs, the "▾" and the switcher.
    let row_top = [
        tab_rect(&app, 0),
        tab_rect(&app, 1),
        text(&out, "▾").1,
        text(&out, "main").1,
    ]
    .iter()
    .map(Rect::top)
    .fold(f32::INFINITY, f32::min);
    for (name, opener) in [
        ("▾", text(&out, "▾").1),
        ("the switcher", text(&out, "main").1),
    ] {
        let at = opener.center();
        app.frame(FrameIn::new(vec![Event::PointerMoved(at)]));
        app.frame(FrameIn::new(crate::test_events::click_at(at)));
        for _ in 0..4 {
            app.frame(FrameIn::idle());
        }
        let open = drop_downs(&app);
        assert_eq!(open.len(), 1, "{name} opened one drop-down: {open:?}");
        assert!(
            window.contains_rect(open[0]),
            "{name}: {:?} is outside {window:?}",
            open[0]
        );
        assert!(
            open[0].bottom() <= row_top + 0.5,
            "{name}: {:?} covers the tab bar's row, from {row_top}",
            open[0]
        );
        // Closed again by Escape before the next.
        app.frame(FrameIn::new(vec![crate::test_events::press(
            egui::Key::Escape,
        )]));
        for _ in 0..2 {
            app.frame(FrameIn::idle());
        }
        assert!(drop_downs(&app).is_empty(), "{name} closed");
    }
}

/// Whether `out` drew `label` as a text.
fn drew(out: &egui::FullOutput, label: &str) -> bool {
    super::test_support::shapes(out)
        .into_iter()
        .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == label))
}

/// The window's own mode reaches the tab menu and the New ▾ list it draws: a second window is offered in switcher
/// mode and not in single window mode.
#[test]
fn the_tab_menu_and_the_new_list_follow_the_windows_mode() {
    use witty_config::WindowMode;
    for (mode, offered) in [(WindowMode::Single, false), (WindowMode::Switcher, true)] {
        let open = |opener: &dyn Fn(&ClientApp, &egui::FullOutput) -> (Pos2, PointerButton)| {
            let mut app = two_tabs();
            app.settings.get_mut().workspaces.window_mode = mode;
            let out = settle(&mut app);
            let (at, which) = opener(&app, &out);
            app.frame(FrameIn::new(vec![Event::PointerMoved(at)]));
            app.frame(FrameIn::new(vec![
                button(at, which, true, Modifiers::NONE),
                button(at, which, false, Modifiers::NONE),
            ]));
            settle(&mut app)
        };
        let tab_menu = open(&|app, _| (tab_rect(app, 1).center(), Secondary));
        assert!(drew(&tab_menu, "Close Others"), "{mode:?}: no tab menu");
        assert_eq!(drew(&tab_menu, "Move to New Window"), offered, "{mode:?}");
        let list = open(&|_, out| (last_arrow(out).center(), Primary));
        assert!(drew(&list, "Split Right"), "{mode:?}: no list");
        assert_eq!(drew(&list, "New Window"), offered, "{mode:?}");
    }
}

/// The rect of the last "▾" drawn: the tab bar's (the menu bar's come first).
fn last_arrow(out: &egui::FullOutput) -> Rect {
    super::test_support::shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "▾" => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .next_back()
        .expect("the tab bar's ▾ is drawn")
}

/// Frames until the layout and any menu settle: the last one's output.
fn settle(app: &mut ClientApp) -> egui::FullOutput {
    let mut out = app.frame(FrameIn::idle());
    for _ in 0..4 {
        out = app.frame(FrameIn::idle());
    }
    out
}
