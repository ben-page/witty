//! The overlay's tests: the keyboard, keys, preview subscription, opening and
//! closing, dialogs and the outcomes the app carries out. Logic level only:
//! drawing is checked by hand.

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers};
use witty_config::{Action, Chord, default_bindings, parse_chord};
use witty_protocol::{
    AttachTo, ClientMsg, KeyEvent, KeyKind, MAX_SEARCH_PATTERN, OverviewRequest, OverviewView,
    StatusView, TerminalId, WorkspaceId,
};

use super::dialogs::OverviewDialog;
use super::feedback::{Backdrop, Feedback, MenuFeedback, OverviewFacts};
use super::menu_state::RowMenu;
use super::overlay::{Effect, KeyboardAt, OverviewState};
use super::overlay_types::ToolbarItem;
use super::preview_state::{RESIZE_DWELL, SEEN_DWELL};
use super::tests::{
    by_workspace, facts, four_is, frame, frame_with, mine, open, overlay_sample, own, press, sent,
    t, tab, term, ws,
};
use super::{GroupBy, ListOptions, Row, StateFilter, quit_all_text};
use crate::input::key_event;
use crate::mirror::test_views::update;
use crate::test_events::{press_with, release};
use crate::window_target::WindowTarget;

const CTRL_SHIFT: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: true,
    mac_cmd: false,
    command: true,
};

fn row_of(s: &OverviewState, id: u64) -> usize {
    s.rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id: x, .. } if *x == t(id)))
        .expect("the terminal's row")
}

/// Moves the keys to `to` as the user does: Ctrl+Tab, or Ctrl+Shift+Tab
/// when `to` is the previous one.
fn keyboard_on(s: &mut OverviewState, to: KeyboardAt) {
    if s.keyboard() == to {
        return;
    }
    let mods = if s.keyboard().next() == to {
        Modifiers::CTRL
    } else {
        CTRL_SHIFT
    };
    press(s, &press_with(Key::Tab, mods));
    assert_eq!(s.keyboard(), to);
}

/// The keys on the toolbar's Show (the workspace view's filter), as the
/// user gets there: Ctrl+F, then Tab.
fn focus_show(s: &mut OverviewState) {
    press(s, &ctrl_f());
    press(s, &press_with(Key::Tab, Modifiers::NONE));
    assert_eq!(
        (s.keyboard(), s.toolbar_item()),
        (KeyboardAt::Toolbar, ToolbarItem::Show)
    );
}

/// The overlay with terminal 3 (another window's) selected and the
/// keyboard in the preview.
fn previewing_3() -> OverviewState {
    let mut s = open();
    s.select(row_of(&s, 3));
    keyboard_on(&mut s, KeyboardAt::Preview);
    s.take_effects();
    s
}

/// The key event the client sends for a press of `key` that types nothing.
fn key_press(key: Key, modifiers: Modifiers) -> KeyEvent {
    key_event(key, Some(key), modifiers, KeyKind::Press, "").expect("a key event")
}

fn send_key(term: u64, event: KeyEvent) -> Effect {
    Effect::Send(ClientMsg::Key {
        term: t(term),
        event,
    })
}

/// Typing into `term` (the window returns it to the live screen first).
fn typing(term: u64) -> Effect {
    Effect::Typing(t(term))
}

fn send_text(term: u64, text: &str) -> Effect {
    Effect::Send(ClientMsg::Text {
        term: t(term),
        text: witty_protocol::WireText::try_new(text).expect("within the cap"),
    })
}

#[test]
fn focus_cycles_list_toolbar_preview() {
    assert_eq!(KeyboardAt::List.next(), KeyboardAt::Toolbar);
    assert_eq!(KeyboardAt::Toolbar.next(), KeyboardAt::Preview);
    assert_eq!(KeyboardAt::Preview.next(), KeyboardAt::List);
    assert_eq!(KeyboardAt::List.prev(), KeyboardAt::Preview);
    assert_eq!(KeyboardAt::Preview.prev(), KeyboardAt::Toolbar);
    assert_eq!(KeyboardAt::Toolbar.prev(), KeyboardAt::List);

    let mut s = open();
    assert_eq!(s.keyboard(), KeyboardAt::List);
    let ctrl_tab = press_with(Key::Tab, Modifiers::CTRL);
    press(&mut s, &ctrl_tab);
    assert_eq!(s.keyboard(), KeyboardAt::Toolbar);
    press(&mut s, &ctrl_tab);
    assert_eq!(s.keyboard(), KeyboardAt::Preview);
    // In the preview Ctrl+Tab still cycles: it never reaches the terminal.
    press(&mut s, &ctrl_tab);
    assert_eq!(s.keyboard(), KeyboardAt::List);
    press(&mut s, &press_with(Key::Tab, CTRL_SHIFT));
    assert_eq!(s.keyboard(), KeyboardAt::Preview);
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn only_the_preview_with_the_keys_is_typed_into() {
    let mut s = previewing_3();
    assert_eq!(s.typing_target(), Some(t(3)));
    keyboard_on(&mut s, KeyboardAt::List);
    assert_eq!(s.typing_target(), None);
    keyboard_on(&mut s, KeyboardAt::Toolbar);
    assert_eq!(s.typing_target(), None);
}

#[test]
fn escape_closes_only_from_list_or_toolbar() {
    let esc = press_with(Key::Escape, Modifiers::NONE);
    let mut s = open();
    press(&mut s, &esc);
    assert_eq!(s.take_effects(), vec![Effect::Close]);

    keyboard_on(&mut s, KeyboardAt::Toolbar);
    press(&mut s, &esc);
    assert_eq!(s.take_effects(), vec![Effect::Close]);

    let mut s = previewing_3();
    press(&mut s, &esc);
    assert_eq!(
        s.take_effects(),
        vec![
            typing(3),
            send_key(3, key_press(Key::Escape, Modifiers::NONE))
        ]
    );
}

#[test]
fn preview_keys_go_to_the_terminal_except_overlay_chords() {
    let mut s = previewing_3();
    press(&mut s, &Event::Text("a".into()));
    press(&mut s, &press_with(Key::C, Modifiers::CTRL));
    // Another action's chord (Scroll Page Up) is the terminal's here.
    press(&mut s, &press_with(Key::PageUp, Modifiers::SHIFT));
    assert_eq!(
        s.take_effects(),
        vec![
            typing(3),
            send_text(3, "a"),
            typing(3),
            send_key(3, key_press(Key::C, Modifiers::CTRL)),
            typing(3),
            send_key(3, key_press(Key::PageUp, Modifiers::SHIFT)),
        ]
    );

    // The Overview's binding toggles it through the one owner.
    press(&mut s, &press_with(Key::O, CTRL_SHIFT));
    assert_eq!(
        s.take_effects(),
        vec![Effect::RunAction(Action::OpenOverview)]
    );

    // Paste asks for the clipboard; the text goes to the previewed terminal.
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    assert_eq!(s.take_effects(), vec![Effect::RequestPaste]);
    press(&mut s, &Event::Paste("hi".into()));
    assert_eq!(
        s.take_effects(),
        vec![Effect::Paste {
            term: t(3),
            text: "hi".into(),
        }]
    );
    // A paste nobody asked for is dropped.
    press(&mut s, &Event::Paste("stray".into()));
    assert_eq!(s.take_effects(), vec![]);

    // Rebound to Shift+Page Up: that chord now toggles instead of being
    // typed, and Ctrl+Shift+O is the terminal's (its engine decides what it
    // sends).
    let mut rebound: Vec<(Chord, Action)> = default_bindings()
        .into_iter()
        .filter(|(_, a)| *a != Action::OpenOverview)
        .collect();
    rebound.push((
        parse_chord("shift+pageup").expect("chord"),
        Action::OpenOverview,
    ));
    s.set_bindings(&rebound, true);
    press(&mut s, &press_with(Key::O, CTRL_SHIFT));
    press(&mut s, &press_with(Key::PageUp, Modifiers::SHIFT));
    assert_eq!(
        s.take_effects(),
        vec![
            typing(3),
            send_key(3, key_press(Key::O, CTRL_SHIFT)),
            Effect::RunAction(Action::OpenOverview),
        ]
    );
}

#[test]
fn a_preview_key_goes_with_its_text_and_owes_its_release() {
    let mut s = previewing_3();
    // One frame: the press and the text it typed are one key event.
    frame(
        &mut s,
        &[press_with(Key::A, Modifiers::NONE), Event::Text("a".into())],
    );
    let a = key_event(Key::A, Some(Key::A), Modifiers::NONE, KeyKind::Press, "a").expect("event");
    assert_eq!(s.take_effects(), vec![typing(3), send_key(3, a)]);
    assert_eq!(s.preview().typed(), Some(t(3)));

    // Its release is sent, even with the keyboard out of the preview.
    keyboard_on(&mut s, KeyboardAt::List);
    press(&mut s, &release(Key::A, Modifiers::NONE));
    let a_up =
        key_event(Key::A, Some(Key::A), Modifiers::NONE, KeyKind::Release, "").expect("event");
    assert_eq!(s.take_effects(), vec![send_key(3, a_up)]);

    // A press whose preview changes before the release: the release is not
    // sent to the new preview.
    keyboard_on(&mut s, KeyboardAt::Preview);
    press(&mut s, &press_with(Key::Escape, Modifiers::NONE));
    s.take_effects();
    s.select(row_of(&s, 4));
    s.take_effects();
    press(&mut s, &release(Key::Escape, Modifiers::NONE));
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn selection_change_sends_preview_for_own_terminals_too() {
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        by_workspace(),
    );
    s.set_own(own());
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    // Opened on this window's focused terminal: the server learns it is
    // the one looked at, but streams nothing it already streams.
    assert_eq!(s.preview().term(), Some(t(1)));
    assert_eq!(
        sent(&mut s),
        vec![
            ClientMsg::SubscribeOverview { on: true },
            ClientMsg::Preview { term: Some(t(1)) },
        ]
    );
    assert!(!s.streams(t(1)));

    // Another own terminal: its preview once, and no stream stopped.
    s.select(row_of(&s, 2));
    assert_eq!(
        s.take_effects(),
        vec![
            Effect::FinishPreview(t(1), vec![]),
            Effect::Send(ClientMsg::Preview { term: Some(t(2)) })
        ]
    );
    assert!(!s.streams(t(2)));
    s.select(row_of(&s, 2));
    assert_eq!(s.take_effects(), vec![]);

    // Another window's terminal: streamed.
    s.select(row_of(&s, 3));
    assert_eq!(
        s.take_effects(),
        vec![
            Effect::FinishPreview(t(2), vec![]),
            Effect::Send(ClientMsg::Preview { term: Some(t(3)) })
        ]
    );
    assert!(s.streams(t(3)));
    // A new view with the same selection: nothing again.
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    assert_eq!(s.take_effects(), vec![]);

    // Back to an own terminal: 3's stream stops.
    s.select(row_of(&s, 1));
    assert_eq!(
        s.take_effects(),
        vec![
            Effect::FinishPreview(t(3), vec![]),
            Effect::StreamStopped(t(3)),
            Effect::Send(ClientMsg::Preview { term: Some(t(1)) }),
        ]
    );
    assert_eq!(s.streamed(), None);

    // Down from terminal 2 lands on the docs section (no preview), then 3.
    s.select(row_of(&s, 2));
    s.take_effects();
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    assert_eq!(s.preview().term(), None);
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: None }]);
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    assert_eq!(s.preview().term(), Some(t(3)));
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: Some(t(3)) }]);
}

#[test]
fn an_own_background_tab_preview_reads_the_window_copy_its_stream_feeds() {
    // Terminal 2 is in this window's workspace, in a tab that may be in the
    // background: the server streams it for the preview (it is in no
    // visible pane), and its updates go to the window's copy, which is the
    // screen the preview reads for an own terminal.
    let mut s = open();
    s.select(row_of(&s, 2));
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: Some(t(2)) }]);
    // An own terminal is no stream the window routes to the preview.
    assert_eq!(s.streamed(), None);
    let mut copy = crate::term_view::TermView::default();
    copy.apply(&update(2, 1));
    let screen = s.screen(Some(&copy)).expect("the window's copy");
    assert!(std::ptr::eq(screen, &raw const copy));
    // The resubscribe after a reconnect asks for it again.
    assert_eq!(
        s.resubscribe(),
        vec![
            ClientMsg::SubscribeOverview { on: true },
            ClientMsg::Preview { term: Some(t(2)) },
        ]
    );
}

#[test]
fn selection_follows_its_row_when_the_view_changes() {
    let mut s = open();
    s.select(row_of(&s, 4));
    s.take_effects();
    let mut v = overlay_sample();
    // A new workspace shown first moves every row down.
    let mut workspaces = v.workspaces.into_vec();
    workspaces.insert(
        0,
        ws(
            9,
            "new",
            Some(9),
            None,
            vec![tab(90, "x", vec![term(9, "x", StatusView::Idle)])],
        ),
    );
    v.workspaces = witty_protocol::WireVec::cut(workspaces);
    s.set_view(v);
    s.refresh(&[], mine());
    assert_eq!(s.selected_row(), s.rows().get(row_of(&s, 4)));
    assert_eq!(s.preview().term(), Some(t(4)));
    assert_eq!(sent(&mut s), vec![]);
}

#[test]
fn opening_and_closing_subscribe_and_unsubscribe() {
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        None,
        &default_bindings(),
        true,
        by_workspace(),
    );
    assert_eq!(
        s.take_effects(),
        vec![Effect::Send(ClientMsg::SubscribeOverview { on: true })]
    );
    assert_eq!(
        OverviewState::closing(),
        [
            ClientMsg::SubscribeOverview { on: false },
            ClientMsg::Preview { term: None },
        ]
    );
}

#[test]
fn opening_previews_the_focused_terminal_before_the_view_arrives() {
    // The server counts only the preview as looked at while the Overview is
    // open: the focused pane stays looked at from the first message on.
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        by_workspace(),
    );
    s.set_own(own());
    assert_eq!(s.preview().term(), Some(t(1)));
    assert_eq!(
        sent(&mut s),
        vec![
            ClientMsg::SubscribeOverview { on: true },
            ClientMsg::Preview { term: Some(t(1)) },
        ]
    );
    assert_eq!(
        s.resubscribe(),
        vec![
            ClientMsg::SubscribeOverview { on: true },
            ClientMsg::Preview { term: Some(t(1)) },
        ]
    );
    // The first selection is that terminal: nothing to send again.
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    assert_eq!(s.selected_row(), s.rows().get(row_of(&s, 1)));
    assert_eq!(s.take_effects(), vec![]);
    assert!(!s.streams(t(1)));

    // A focused terminal the list leaves out: the first selection differs
    // and is sent.
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        ListOptions {
            filter: StateFilter::Only(StatusView::NeedsYou),
            ..by_workspace()
        },
    );
    s.set_own(own());
    s.take_effects();
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    assert_eq!(s.preview().term(), Some(t(3)));
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: Some(t(3)) }]);
}

#[test]
fn a_connection_that_becomes_live_gets_the_subscription_and_preview_again() {
    // Opened before the connection was live: the opening subscribe was dropped.
    let s = OverviewState::new(
        OverviewRequest::Show,
        None,
        &default_bindings(),
        true,
        by_workspace(),
    );
    assert_eq!(
        s.resubscribe(),
        vec![ClientMsg::SubscribeOverview { on: true }]
    );
    // A streamed preview is asked for again too.
    let mut s = open();
    s.select(row_of(&s, 4));
    s.take_effects();
    assert_eq!(
        s.resubscribe(),
        vec![
            ClientMsg::SubscribeOverview { on: true },
            ClientMsg::Preview { term: Some(t(4)) },
        ]
    );
}

/// Looking sends no `Resize`: opening, selecting rows and moving the keyboard (the overlay has no fit before
/// the window syncs its box; the typing path is tested through the window, `overview_resize_tests`).
#[test]
fn overlay_sends_resize_only_before_input() {
    let mut all = Vec::new();
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        by_workspace(),
    );
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    all.extend(sent(&mut s));
    for i in 0..s.rows().len() {
        s.select(i);
        all.extend(sent(&mut s));
    }
    for k in [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::PageUp,
        Key::PageDown,
        Key::Home,
        Key::End,
    ] {
        press(&mut s, &press_with(k, Modifiers::NONE));
        all.extend(sent(&mut s));
    }
    s.select(row_of(&s, 3));
    keyboard_on(&mut s, KeyboardAt::Preview);
    for k in [Key::PageUp, Key::PageDown, Key::ArrowUp, Key::Enter] {
        press(&mut s, &press_with(k, Modifiers::NONE));
        press(&mut s, &press_with(k, Modifiers::SHIFT));
    }
    all.extend(sent(&mut s));
    all.extend(OverviewState::closing());
    assert!(all.contains(&ClientMsg::Preview { term: Some(t(3)) }));
    let bad: Vec<&ClientMsg> = all
        .iter()
        .filter(|m| {
            matches!(
                m,
                ClientMsg::Resize { .. }
                    | ClientMsg::Scroll { .. }
                    | ClientMsg::ScrollToBottom { .. }
                    | ClientMsg::ScrollToOffset { .. }
                    | ClientMsg::Mouse { .. }
            )
        })
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn confirm_quit_all_request_opens_the_list_dialog() {
    let mut s = OverviewState::new(
        OverviewRequest::ConfirmQuitAll,
        None,
        &default_bindings(),
        true,
        by_workspace(),
    );
    // The list needs the view, which follows the subscription.
    assert_eq!(s.take_dialog(), None);
    s.set_view(overlay_sample());
    assert_eq!(
        s.take_dialog(),
        Some(OverviewDialog::QuitAll {
            text: quit_all_text(&overlay_sample())
        })
    );
    // Only once.
    s.set_view(overlay_sample());
    assert_eq!(s.take_dialog(), None);

    // Asked again while open: at once.
    let mut s = open();
    s.request(OverviewRequest::ConfirmQuitAll);
    assert!(matches!(
        s.take_dialog(),
        Some(OverviewDialog::QuitAll { .. })
    ));
    let mut s = open();
    s.request(OverviewRequest::Show);
    assert_eq!(s.take_dialog(), None);
}

#[test]
fn list_keys_open_end_and_rename() {
    let mut s = open();
    // Enter on this window's terminal: reveal it and close.
    press(&mut s, &press_with(Key::Enter, Modifiers::NONE));
    assert_eq!(
        s.take_effects(),
        vec![
            Effect::Send(ClientMsg::Reveal {
                term: t(1),
                activation_token: None,
            }),
            Effect::Close,
        ]
    );
    // Delete closes the terminal, with the question to ask if a program is running in it.
    s.select(row_of(&s, 2));
    s.take_effects();
    press(&mut s, &press_with(Key::Delete, Modifiers::NONE));
    assert_eq!(
        s.take_effects(),
        vec![Effect::CloseTerminal {
            term: t(2),
            question: crate::command::CloseQuestion::Overview {
                title: "cargo watch".into(),
                other_workspace: None
            },
        }]
    );
    assert_eq!(s.take_dialog(), None);
}

#[test]
fn row_menu_opens_from_the_keyboard_and_runs_its_entry() {
    let mut s = open();
    s.select(row_of(&s, 3));
    s.take_effects();
    press(&mut s, &press_with(Key::Enter, Modifiers::CTRL));
    let menu = s.menu().expect("the row menu is open").actions().to_vec();
    assert_eq!(menu[0], super::RowAction::Open);
    // Escape closes the menu, not the overlay.
    press(&mut s, &press_with(Key::Escape, Modifiers::NONE));
    assert!(s.menu().is_none());
    assert_eq!(s.take_effects(), vec![]);

    // The Menu key opens it too; Down then Enter runs the second entry.
    press(&mut s, &press_with(Key::Menu, Modifiers::NONE));
    let second = s.menu().expect("open").actions()[1];
    assert_eq!(second, super::RowAction::Rename);
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    press(&mut s, &press_with(Key::Enter, Modifiers::NONE));
    assert!(s.menu().is_none());
    assert_eq!(
        s.take_dialog(),
        Some(OverviewDialog::Rename {
            tab: witty_protocol::TabId::from(20),
            title: "claude".into(),
        })
    );
}

#[test]
fn filter_keys_change_the_filter() {
    let mut s = open();
    focus_show(&mut s);
    press(&mut s, &press_with(Key::ArrowRight, Modifiers::NONE));
    assert_eq!(
        s.list_options().filter,
        StateFilter::Only(StatusView::NeedsYou)
    );
    s.refresh(&[], mine());
    let terminals: Vec<TerminalId> = s
        .rows()
        .iter()
        .filter_map(|r| match r {
            Row::Terminal { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(terminals, [t(3)]);
    press(&mut s, &press_with(Key::ArrowLeft, Modifiers::NONE));
    assert_eq!(s.list_options().filter, StateFilter::All);
    press(&mut s, &press_with(Key::ArrowLeft, Modifiers::NONE));
    assert_eq!(
        s.list_options().filter,
        StateFilter::Only(StatusView::NewOutput)
    );
}

#[test]
fn the_previewed_terminal_streams_into_the_preview_view() {
    let mut s = open();
    // This window's own terminal is not streamed: its screen is here.
    assert!(!s.streams(t(1)));
    s.select(row_of(&s, 3));
    assert!(s.streams(t(3)));
    assert!(!s.streams(t(4)));
    s.apply_preview(&update(3, 7));
    let v = s.screen(None).expect("the preview's screen");
    assert_eq!((v.grid.cols(), v.grid.rows()), (4, 2));
    assert_eq!(v.grid.row(0)[0].text, "$");
    // Another terminal selected: the old screen is dropped.
    s.select(row_of(&s, 4));
    assert!(s.screen(None).is_none());
}

#[test]
fn the_window_wakes_when_the_previews_rest_ends() {
    let t0 = Instant::now();
    let mut s = open();
    s.select(row_of(&s, 3));
    // Terminal 3 is 4x2; the box fits 2x1.
    s.apply_preview(&update(3, 7));
    s.sync_shown(None, (2, 1));
    s.take_effects();
    assert_eq!(s.seen(true, t0), vec![]);
    assert_eq!(s.rested(true, false, t0), None);
    assert_eq!(s.dwell_left(t0), Some(RESIZE_DWELL));
    let due = t0 + RESIZE_DWELL;
    let resize = ClientMsg::Resize {
        term: t(3),
        cols: 2,
        rows: 1,
        cell_px: None,
    };
    assert_eq!(s.rested(true, false, due), Some(resize));
    // Then the seen dwell's end.
    assert_eq!(s.dwell_left(due), SEEN_DWELL.checked_sub(RESIZE_DWELL));
}

#[test]
fn the_preview_is_marked_seen_after_a_focused_dwell() {
    let t0 = Instant::now();
    let mut s = open();
    s.select(row_of(&s, 4));
    s.take_effects();
    // Unfocused time does not count.
    assert_eq!(s.seen(false, t0), vec![]);
    assert_eq!(s.seen(false, t0 + SEEN_DWELL * 2), vec![]);
    let focused_at = t0 + SEEN_DWELL * 2;
    assert_eq!(s.seen(true, focused_at), vec![]);
    assert_eq!(s.dwell_left(focused_at), Some(SEEN_DWELL));
    let almost = focused_at + SEEN_DWELL.saturating_sub(Duration::from_millis(1));
    assert_eq!(s.seen(true, almost), vec![]);
    let due = focused_at + SEEN_DWELL;
    assert_eq!(s.seen(true, due), vec![ClientMsg::MarkSeen { term: t(4) }]);
    assert_eq!(s.seen(true, due), vec![]);
    assert_eq!(s.dwell_left(due), None);
    // Needs you is not cleared by looking.
    s.select(row_of(&s, 3));
    assert_eq!(s.seen(true, due + SEEN_DWELL * 2), vec![]);
}

#[test]
fn a_preview_that_is_not_drawn_marks_nothing_seen() {
    let t0 = Instant::now();
    let mut s = open();
    s.select(row_of(&s, 4));
    s.set_preview_drawn(false);
    assert_eq!(s.seen(true, t0), vec![]);
    let later = t0 + SEEN_DWELL * 2;
    assert_eq!(s.seen(true, later), vec![]);
    // The dwell starts once the window has room for it.
    s.set_preview_drawn(true);
    assert_eq!(s.seen(true, later), vec![]);
    let seen = s.seen(true, later + SEEN_DWELL);
    assert_eq!(seen, vec![ClientMsg::MarkSeen { term: t(4) }]);
}

/// The sample with a second Done terminal (5) in the detached workspace,
/// and terminal 4 as `four`.
fn two_done(four: StatusView) -> OverviewView {
    let mut v = overlay_sample();
    v.workspaces[2].tabs[0].terminals = [term(4, "logs", four)].into();
    v.workspaces[2]
        .tabs
        .try_push(tab(31, "tests", vec![term(5, "tests", StatusView::Done)]))
        .expect("within the cap");
    v
}

#[test]
fn under_the_done_filter_only_the_dwelled_on_row_is_marked_seen_and_stays() {
    let t0 = Instant::now();
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        by_workspace(),
    );
    s.set_view(two_done(StatusView::Done));
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.refresh(&[], mine());
    s.take_effects();
    assert_eq!(s.preview().term(), Some(t(4)));
    assert_eq!(s.seen(true, t0), vec![], "not on sight");
    let due = t0 + SEEN_DWELL;
    assert_eq!(s.seen(true, due), vec![ClientMsg::MarkSeen { term: t(4) }]);

    // The server clears it: the row stays selected (pinned), nothing moves
    // on to terminal 5, and 5 is never marked seen while not dwelled on.
    s.set_view(two_done(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(s.selected_row(), s.rows().get(row_of(&s, 4)));
    assert_eq!(s.preview().term(), Some(t(4)));
    assert_eq!(sent(&mut s), vec![], "no new preview");
    assert_eq!(s.seen(true, due + SEEN_DWELL * 5), vec![]);

    // The selection leaving it releases the pin; 5 waits for its own dwell.
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    s.refresh(&[], mine());
    assert_eq!(s.preview().term(), Some(t(5)));
    assert!(
        !s.rows()
            .iter()
            .any(|r| matches!(r, Row::Terminal { id, .. } if *id == t(4))),
        "the cleared row went with the selection"
    );
    let moved = due + SEEN_DWELL * 5;
    assert_eq!(s.seen(true, moved), vec![]);
    assert_eq!(
        s.seen(true, moved + SEEN_DWELL),
        vec![ClientMsg::MarkSeen { term: t(5) }]
    );
}

#[test]
fn a_filter_change_never_pins_the_selected_row() {
    let mut s = open();
    // Terminal 1 (Idle) is selected; Only(Done) does not keep it.
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.refresh(&[], mine());
    assert!(
        !s.rows()
            .iter()
            .any(|r| matches!(r, Row::Terminal { id, .. } if *id == t(1)))
    );
    assert_eq!(s.preview().term(), Some(t(4)));
}

#[test]
fn typing_into_the_preview_marks_it_seen_at_once() {
    let t0 = Instant::now();
    let mut s = open();
    s.select(row_of(&s, 4));
    keyboard_on(&mut s, KeyboardAt::Preview);
    s.take_effects();
    assert_eq!(s.seen(true, t0), vec![]);
    press(&mut s, &Event::Text("x".into()));
    assert_eq!(s.take_effects(), vec![typing(4), send_text(4, "x")]);
    assert_eq!(s.seen(true, t0), vec![ClientMsg::MarkSeen { term: t(4) }]);
}

#[test]
fn open_reveals_a_terminal_and_launches_or_attaches_a_workspace() {
    // The app implements these effects' handlers.
    let mut s = open();
    s.select(row_of(&s, 3));
    s.take_effects();
    s.choose(super::RowAction::Open, facts());
    assert_eq!(s.take_effects(), vec![Effect::Reveal(t(3))]);
    s.choose(
        super::RowAction::Open,
        OverviewFacts {
            has_workspace: false,
            ..facts()
        },
    );
    assert_eq!(
        s.take_effects(),
        vec![Effect::Reveal(t(3)), Effect::CloseWindow]
    );

    let ops = s
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Workspace { id, .. } if *id == WorkspaceId::from(3)))
        .expect("the detached workspace");
    s.select(ops);
    s.take_effects();
    s.choose(super::RowAction::OpenWorkspace, facts());
    assert_eq!(
        s.take_effects(),
        vec![Effect::Launch(WindowTarget::Workspace(WorkspaceId::from(
            3
        )))]
    );
    s.choose(
        super::RowAction::OpenWorkspace,
        OverviewFacts {
            has_workspace: false,
            ..facts()
        },
    );
    assert_eq!(
        s.take_effects(),
        vec![
            Effect::AttachHere(AttachTo::Workspace(WorkspaceId::from(3))),
            Effect::Close,
        ]
    );
}

#[test]
fn late_updates_of_a_stopped_preview_are_dropped_and_the_live_screen_wins() {
    let mut s = open();
    // A (terminal 3) is previewed: its updates go to the preview.
    s.select(row_of(&s, 3));
    s.take_effects();
    assert_eq!(s.streamed(), Some(t(3)));
    let mut first = update(3, 1);
    first.modes.app_cursor = true;
    s.apply_preview(&first);

    // B (terminal 4) is previewed: the window learns A's stream stopped,
    // and an update for A still in flight is dropped (no copy is made).
    s.select(row_of(&s, 4));
    let effects = s.take_effects();
    assert_eq!(effects[0], Effect::FinishPreview(t(3), vec![]));
    assert_eq!(effects[1], Effect::StreamStopped(t(3)));
    assert_eq!(s.streamed(), Some(t(4)));

    // Back to A: streamed again, so its updates are the preview's even if
    // still listed as stopped, and its screen (with its modes) is the live
    // one, not a stale copy the window may hold.
    s.select(row_of(&s, 3));
    assert_eq!(s.streamed(), Some(t(3)));
    s.apply_preview(&first);
    // The window passes its copy only for its own terminals, so A's screen
    // and modes are the preview's.
    let screen = s.screen(None).expect("the live preview");
    assert!(screen.modes.app_cursor);
    assert_eq!(screen.grid.row(0)[0].text, "$");
}

#[test]
fn two_selections_in_one_frame_stop_each_stream_once() {
    let release = release(Key::Escape, Modifiers::NONE);
    let mut s = open();
    // Another window's terminal, its screen streamed and a key held in it.
    s.select(row_of(&s, 3));
    s.apply_preview(&update(3, 1));
    keyboard_on(&mut s, KeyboardAt::Preview);
    press(&mut s, &press_with(Key::Escape, Modifiers::NONE));
    let held = send_key(3, key_press(Key::Escape, Modifiers::NONE));
    // Then, before the window takes the effects, one of the window's own
    // and the other window's terminal again.
    s.select(row_of(&s, 1));
    s.select(row_of(&s, 3));
    let effects = s.take_effects();
    assert!(effects.contains(&held), "{effects:?}");
    let stopped: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::StreamStopped(_)))
        .collect();
    assert_eq!(stopped, [&Effect::StreamStopped(t(3))], "{effects:?}");
    let last_preview = effects.iter().rev().find_map(|e| match e {
        Effect::Send(ClientMsg::Preview { term }) => Some(*term),
        _ => None,
    });
    assert_eq!(last_preview, Some(Some(t(3))), "{effects:?}");
    assert_eq!(s.streamed(), Some(t(3)));
    // The stream starts again: the screen it had is not shown, nor an
    // update for a terminal it does not stream.
    assert!(s.screen(None).is_none());
    s.apply_preview(&update(1, 2));
    assert!(s.screen(None).is_none(), "terminal 1's update shown");
    // The old preview already released it. The physical release sends nothing.
    press(&mut s, &release);
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn a_paste_goes_only_to_the_terminal_it_was_asked_for() {
    let mut s = previewing_3();
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    assert_eq!(s.take_effects(), vec![Effect::RequestPaste]);
    // The selection moves before the clipboard answers: dropped.
    s.select(row_of(&s, 4));
    s.take_effects();
    press(&mut s, &Event::Paste("rm -rf ~\n".into()));
    assert_eq!(s.take_effects(), vec![]);

    // Asked and answered on the same terminal: handed to the window, which
    // checks it against the terminal's paste mode (the server frames it).
    let mut s = previewing_3();
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    s.take_effects();
    press(&mut s, &Event::Paste("ls".into()));
    assert_eq!(
        s.take_effects(),
        vec![Effect::Paste {
            term: t(3),
            text: "ls".into(),
        }]
    );

    // Answered after the keyboard left the preview: dropped, and a later
    // paste in the preview is not taken as the answer.
    let mut s = previewing_3();
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    keyboard_on(&mut s, KeyboardAt::List);
    press(&mut s, &Event::Paste("x".into()));
    keyboard_on(&mut s, KeyboardAt::Preview);
    press(&mut s, &Event::Paste("y".into()));
    assert_eq!(s.take_effects(), vec![Effect::RequestPaste]);
}

#[test]
fn a_preview_paste_is_left_for_the_window_to_check() {
    let mut s = previewing_3();
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    s.take_effects();
    press(&mut s, &Event::Paste("rm -rf ~\n".into()));
    assert_eq!(
        s.take_effects(),
        vec![Effect::Paste {
            term: t(3),
            text: "rm -rf ~\n".into(),
        }]
    );
}

#[test]
fn paste_raws_chord_is_not_taken_in_the_preview() {
    let mut s = previewing_3();
    let chord = parse_chord("ctrl+alt+v").expect("chord");
    let mut bindings = default_bindings();
    bindings.push((chord, Action::PasteRaw));
    s.set_bindings(&bindings, true);
    let mods = Modifiers {
        alt: true,
        ctrl: true,
        ..Modifiers::NONE
    };
    press(&mut s, &press_with(Key::V, mods));
    let effects = s.take_effects();
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::RequestPaste | Effect::Paste { .. })),
        "{effects:?}"
    );
    // A later clipboard answer is not taken either.
    press(&mut s, &Event::Paste("x".into()));
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn the_preview_types_the_paste_chord_while_witty_mode_is_off() {
    let mut s = previewing_3();
    s.set_bindings(&default_bindings(), false);
    // The Paste chord would reach a terminal: it is the program's.
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    assert_eq!(
        s.take_effects(),
        vec![typing(3), send_key(3, key_press(Key::V, CTRL_SHIFT))]
    );
    press(&mut s, &Event::Paste("x".into()));
    assert_eq!(s.take_effects(), vec![], "no paste was asked for");
    // The Overview's own chord still closes it.
    press(&mut s, &press_with(Key::O, CTRL_SHIFT));
    assert_eq!(
        s.take_effects(),
        vec![Effect::RunAction(Action::OpenOverview)]
    );
    // On again: the preview takes the Paste chord.
    s.set_bindings(&default_bindings(), true);
    press(&mut s, &press_with(Key::V, CTRL_SHIFT));
    assert_eq!(s.take_effects(), vec![Effect::RequestPaste]);
}

/// The Witty mode toggle's chord, Ctrl+Shift+L, `repeat` or not.
fn toggle_chord(repeat: bool) -> Event {
    crate::test_events::key_event(Key::L, true, repeat, CTRL_SHIFT)
}

#[test]
fn the_toggle_works_in_every_part_of_the_overview() {
    let toggles = vec![Effect::RunAction(Action::ToggleWittyMode)];
    for witty_mode in [true, false] {
        for at in [KeyboardAt::List, KeyboardAt::Toolbar, KeyboardAt::Preview] {
            let mut s = previewing_3();
            s.set_bindings(&default_bindings(), witty_mode);
            if at == KeyboardAt::Toolbar {
                press(&mut s, &ctrl_f());
            } else {
                keyboard_on(&mut s, at);
            }
            s.take_effects();
            let why = format!("{at:?}, Witty mode {witty_mode}");
            // One toggle per press: its repeats do nothing, and nothing is typed.
            frame(&mut s, &[toggle_chord(false), Event::Text("L".into())]);
            assert_eq!(s.take_effects(), toggles, "{why}");
            frame(&mut s, &[toggle_chord(true), Event::Text("L".into())]);
            assert_eq!(s.take_effects(), vec![], "{why}");
            press(&mut s, &release(Key::L, CTRL_SHIFT));
            assert_eq!(s.take_effects(), vec![], "{why}");
            assert_eq!(s.list_options().query, "", "{why}");
        }
    }
    // Rebound to F9: F9 toggles in the preview, and Ctrl+Shift+L is typed.
    let mut rebound: Vec<(Chord, Action)> = default_bindings()
        .into_iter()
        .filter(|(_, a)| *a != Action::ToggleWittyMode)
        .collect();
    rebound.push((parse_chord("f9").expect("chord"), Action::ToggleWittyMode));
    let mut s = previewing_3();
    s.set_bindings(&rebound, false);
    press(&mut s, &press_with(Key::F9, Modifiers::NONE));
    assert_eq!(s.take_effects(), toggles);
    press(&mut s, &toggle_chord(false));
    assert_eq!(
        s.take_effects(),
        vec![typing(3), send_key(3, key_press(Key::L, CTRL_SHIFT))]
    );
}

#[test]
fn the_search_box_keeps_the_paste_chord_while_witty_mode_is_off() {
    // The box owns the keyboard: the chord never reaches a terminal there.
    let mut s = open();
    s.set_bindings(&default_bindings(), false);
    press(&mut s, &ctrl_f());
    s.take_effects();
    frame(
        &mut s,
        &[press_with(Key::V, CTRL_SHIFT), Event::Text("V".into())],
    );
    assert_eq!(s.take_effects(), vec![Effect::RequestPaste]);
    press(&mut s, &Event::Paste("claude".into()));
    assert_eq!(s.list_options().query, "claude");
}

#[test]
fn recently_closed_folds_from_the_keyboard() {
    let closed = [super::tests::session(7, "htop", Some("/tmp"), None)];
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        ListOptions::default(),
    );
    s.set_view(overlay_sample());
    s.refresh(&closed, mine());
    s.take_effects();
    // The folded header is the last row.
    press(&mut s, &press_with(Key::End, Modifiers::NONE));
    let header = |s: &OverviewState| {
        s.rows()
            .iter()
            .find_map(|r| match r {
                Row::ClosedHeader { collapsed, .. } => Some(*collapsed),
                _ => None,
            })
            .expect("the header")
    };
    assert!(matches!(
        s.selected_row().expect("selected"),
        Row::ClosedHeader { .. }
    ));
    assert_eq!(s.preview().term(), None);
    // Leaving terminal 1 told the server nothing is previewed.
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: None }]);
    assert!(header(&s));
    assert!(!s.rows().iter().any(|r| matches!(r, Row::Closed { .. })));
    // Still selected after the rebuild: Right (or Enter) opens it again.
    press(&mut s, &press_with(Key::ArrowRight, Modifiers::NONE));
    s.refresh(&closed, mine());
    assert!(!header(&s));
    press(&mut s, &press_with(Key::ArrowLeft, Modifiers::NONE));
    s.refresh(&closed, mine());
    assert!(header(&s));
    press(&mut s, &press_with(Key::Enter, Modifiers::NONE));
    s.refresh(&closed, mine());
    assert!(!header(&s));
    press(&mut s, &press_with(Key::Enter, Modifiers::NONE));
    s.refresh(&closed, mine());
    assert!(header(&s));
    assert_eq!(s.take_effects(), vec![]);
}

/// The overlay opened in window 1 in the status view (the default), with
/// terminal 1 focused, Quiet opened and its opening messages taken.
fn open_by_status() -> OverviewState {
    let mut s = OverviewState::new(
        OverviewRequest::Show,
        Some(t(1)),
        &default_bindings(),
        true,
        ListOptions::default(),
    );
    s.set_view(overlay_sample());
    s.toggle_quiet();
    s.refresh(&[], mine());
    s.take_effects();
    s
}

/// The heading terminal `id` is listed under in the status view (`Idle` for
/// Quiet), or `None` when it is not listed.
fn heading_of(s: &OverviewState, id: u64) -> Option<StatusView> {
    let i = s
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id: x, .. } if *x == t(id)))?;
    s.rows()[..i].iter().rev().find_map(|r| match r {
        Row::StatusHeader { status, .. } => Some(*status),
        Row::QuietHeader { .. } => Some(StatusView::Idle),
        _ => None,
    })
}

fn listed_terminals(s: &OverviewState) -> Vec<TerminalId> {
    s.rows()
        .iter()
        .filter_map(|r| match r {
            Row::Terminal { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

fn none() -> Vec<TerminalId> {
    Vec::new()
}

fn ctrl_f() -> Event {
    press_with(Key::F, Modifiers::CTRL)
}

#[test]
fn typing_in_search_edits_the_query_and_sends_nothing() {
    let mut s = open();
    press(&mut s, &ctrl_f());
    assert_eq!(
        (s.keyboard(), s.toolbar_item()),
        (KeyboardAt::Toolbar, ToolbarItem::Search)
    );
    // A printable key's press is ignored: its text carries the character.
    frame(
        &mut s,
        &[
            press_with(Key::C, Modifiers::NONE),
            Event::Text("cla".into()),
        ],
    );
    // Control characters are dropped.
    press(&mut s, &Event::Text("\u{7f}\t".into()));
    press(&mut s, &press_with(Key::Backspace, Modifiers::NONE));
    assert_eq!(s.list_options().query, "cl");
    let effects = s.take_effects();
    assert!(
        !effects.iter().any(|e| matches!(
            e,
            Effect::Send(ClientMsg::Text { .. } | ClientMsg::Key { .. })
        )),
        "{effects:?}"
    );
    s.refresh(&[], mine());
    assert_eq!(listed_terminals(&s), [t(3)]);

    // Down goes to the list; Ctrl+F comes back.
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    assert_eq!(s.keyboard(), KeyboardAt::List);
    press(&mut s, &ctrl_f());
    assert_eq!(s.keyboard(), KeyboardAt::Toolbar);
    press(&mut s, &press_with(Key::Enter, Modifiers::NONE));
    assert_eq!(s.keyboard(), KeyboardAt::List);
    // Text typed in the list is not a search.
    press(&mut s, &Event::Text("x".into()));
    assert_eq!(s.list_options().query, "cl");
    // In the preview the overlay types Ctrl+F into the terminal (while
    // Witty mode is on, the window's menu chord takes it first).
    let mut s = previewing_3();
    press(&mut s, &ctrl_f());
    assert_eq!(s.keyboard(), KeyboardAt::Preview);
    assert_eq!(
        s.take_effects(),
        vec![typing(3), send_key(3, key_press(Key::F, Modifiers::CTRL))]
    );
}

#[test]
fn the_search_box_takes_a_paste_and_no_chord_text() {
    let paste = press_with(Key::V, CTRL_SHIFT);
    let mut s = open();
    press(&mut s, &ctrl_f());
    s.take_effects();
    // The Paste chord asks for the clipboard and types nothing.
    frame(&mut s, &[paste.clone(), Event::Text("V".into())]);
    assert_eq!(s.take_effects(), vec![Effect::RequestPaste]);
    assert_eq!(s.list_options().query, "");
    // A paste with a newline goes into the box, control characters dropped.
    press(&mut s, &Event::Paste("cl\nau\0de".into()));
    assert_eq!(s.list_options().query, "claude");
    assert_eq!(s.take_effects(), vec![]);
    // A bare paste nobody asked for is dropped.
    press(&mut s, &Event::Paste("zz".into()));
    assert_eq!(s.list_options().query, "claude");
    // Alt+letter types nothing; the cap holds.
    frame(
        &mut s,
        &[press_with(Key::X, Modifiers::ALT), Event::Text("x".into())],
    );
    assert_eq!(s.list_options().query, "claude");
    press(&mut s, &paste);
    press(&mut s, &Event::Paste("a".repeat(MAX_SEARCH_PATTERN + 10)));
    assert_eq!(s.list_options().query.len(), MAX_SEARCH_PATTERN);

    // Asked in the box, answered after the keyboard moved to the list.
    let mut s = open();
    press(&mut s, &ctrl_f());
    press(&mut s, &paste);
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    assert_eq!(s.keyboard(), KeyboardAt::List);
    s.take_effects();
    press(&mut s, &Event::Paste("lo".into()));
    assert_eq!(s.list_options().query, "lo");
    assert_eq!(s.take_effects(), vec![]);

    // Asked in the box, answered with the keyboard in the preview: into the
    // box, never to the terminal, and the pin is spent.
    let mut s = previewing_3();
    keyboard_on(&mut s, KeyboardAt::Toolbar);
    press(&mut s, &paste);
    keyboard_on(&mut s, KeyboardAt::Preview);
    s.take_effects();
    press(&mut s, &Event::Paste("cl".into()));
    assert_eq!(s.list_options().query, "cl");
    assert_eq!(s.take_effects(), vec![]);
    press(&mut s, &Event::Paste("again".into()));
    assert_eq!(s.list_options().query, "cl");
    assert_eq!(s.take_effects(), vec![]);
    // A later preview paste still reaches only its terminal.
    press(&mut s, &paste);
    s.take_effects();
    press(&mut s, &Event::Paste("ls".into()));
    assert_eq!(
        s.take_effects(),
        vec![Effect::Paste {
            term: t(3),
            text: "ls".into()
        }]
    );
    assert_eq!(s.list_options().query, "cl");
    // A preview chord's Search pin is not eaten by the preview's own routing:
    // asked in the box, a Backspace press in the preview leaves the pin.
    // The answer comes two frames after the chord.
    let mut s = previewing_3();
    keyboard_on(&mut s, KeyboardAt::Toolbar);
    press(&mut s, &paste);
    frame(
        &mut s,
        &[
            press_with(Key::Tab, Modifiers::CTRL),
            press_with(Key::A, Modifiers::NONE),
        ],
    );
    assert_eq!(s.keyboard(), KeyboardAt::Preview);
    press(&mut s, &Event::Paste("q".into()));
    assert_eq!(s.list_options().query, "q");
}

#[test]
fn a_paste_pin_ends_after_the_frame_its_answer_can_arrive_in() {
    // The window reads the clipboard while painting the frame after the one
    // that asked, and gives its text to the frame after that, or nothing.
    // A paste after that is nobody's.
    let paste = press_with(Key::V, CTRL_SHIFT);
    let mut s = open();
    press(&mut s, &ctrl_f());
    press(&mut s, &paste);
    // An empty clipboard: no answer.
    frame(&mut s, &[]);
    frame(&mut s, &[]);
    press(&mut s, &Event::Paste("zz".into()));
    assert_eq!(s.list_options().query, "");

    // The same in the preview: its terminal gets nothing.
    let mut s = previewing_3();
    press(&mut s, &paste);
    frame(&mut s, &[]);
    frame(&mut s, &[]);
    s.take_effects();
    press(&mut s, &Event::Paste("ls".into()));
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn a_reopened_overview_edits_its_remembered_query() {
    let reopen = |query: &str| {
        let mut s = OverviewState::new(
            OverviewRequest::Show,
            Some(t(1)),
            &default_bindings(),
            true,
            ListOptions {
                query: query.into(),
                ..by_workspace()
            },
        );
        s.set_view(overlay_sample());
        s.refresh(&[], mine());
        s.take_effects();
        s
    };
    let bs = press_with(Key::Backspace, Modifiers::NONE);
    // Backspace first edits the remembered query.
    let mut s = reopen("lo");
    press(&mut s, &ctrl_f());
    press(&mut s, &bs);
    assert_eq!(s.list_options().query, "l");
    press(&mut s, &Event::Text("o".into()));
    assert_eq!(s.list_options().query, "lo");
    // With the row menu open, typing types nothing.
    let mut s = reopen("lo");
    press(&mut s, &press_with(Key::Menu, Modifiers::NONE));
    assert!(s.menu().is_some());
    press(&mut s, &Event::Text("x".into()));
    press(&mut s, &bs);
    assert_eq!(s.list_options().query, "lo");
    // Escape clears, then closes.
    let mut s = reopen("lo");
    press(&mut s, &ctrl_f());
    s.take_effects();
    let esc = press_with(Key::Escape, Modifiers::NONE);
    press(&mut s, &esc);
    assert_eq!(s.list_options().query, "");
    assert_eq!(s.take_effects(), vec![]);
    press(&mut s, &esc);
    assert_eq!(s.take_effects(), vec![Effect::Close]);
    // A remembered query over the cap is cut in both.
    let s = reopen(&"b".repeat(MAX_SEARCH_PATTERN + 5));
    assert_eq!(s.list_options().query.len(), MAX_SEARCH_PATTERN);
}

#[test]
fn the_overview_chord_still_closes_from_search() {
    let mut s = open();
    press(&mut s, &ctrl_f());
    press(&mut s, &Event::Text("cl".into()));
    s.take_effects();
    press(&mut s, &press_with(Key::O, CTRL_SHIFT));
    assert_eq!(
        s.take_effects(),
        vec![Effect::RunAction(Action::OpenOverview)]
    );
    assert_eq!(s.list_options().query, "cl");
}

#[test]
fn escape_clears_the_query_then_closes() {
    let esc = press_with(Key::Escape, Modifiers::NONE);
    // From Search.
    let mut s = open();
    press(&mut s, &ctrl_f());
    press(&mut s, &Event::Text("cl".into()));
    press(&mut s, &esc);
    assert_eq!(s.list_options().query, "");
    assert_eq!(s.take_effects(), vec![]);
    press(&mut s, &esc);
    assert_eq!(s.take_effects(), vec![Effect::Close]);

    // From the list.
    let mut s = open();
    s.set_query("cl");
    press(&mut s, &esc);
    assert_eq!(s.list_options().query, "");
    assert_eq!(s.take_effects(), vec![]);
    press(&mut s, &esc);
    assert_eq!(s.take_effects(), vec![Effect::Close]);
}

#[test]
fn group_by_toggles_and_show_appears_only_in_the_workspace_view() {
    let tab_key = press_with(Key::Tab, Modifiers::NONE);
    let shift_tab = press_with(Key::Tab, Modifiers::SHIFT);
    let mut s = open_by_status();
    press(&mut s, &ctrl_f());
    press(&mut s, &tab_key);
    assert_eq!(s.toolbar_item(), ToolbarItem::GroupBy);
    press(&mut s, &press_with(Key::ArrowRight, Modifiers::NONE));
    assert_eq!(s.list_options().group, GroupBy::Workspace);
    press(&mut s, &tab_key);
    assert_eq!(s.toolbar_item(), ToolbarItem::Search);
    press(&mut s, &tab_key);
    assert_eq!(s.toolbar_item(), ToolbarItem::Show);
    press(&mut s, &shift_tab);
    assert_eq!(s.toolbar_item(), ToolbarItem::Search);
    press(&mut s, &shift_tab);
    assert_eq!(s.toolbar_item(), ToolbarItem::GroupBy);

    // Space and Left toggle too; back in Status, Show is not there.
    press(&mut s, &press_with(Key::Space, Modifiers::NONE));
    assert_eq!(s.list_options().group, GroupBy::Status);
    press(&mut s, &press_with(Key::ArrowLeft, Modifiers::NONE));
    assert_eq!(s.list_options().group, GroupBy::Workspace);
    press(&mut s, &press_with(Key::ArrowLeft, Modifiers::NONE));
    assert_eq!(s.list_options().group, GroupBy::Status);
    press(&mut s, &tab_key);
    assert_eq!(s.toolbar_item(), ToolbarItem::Search);
    press(&mut s, &shift_tab);
    assert_eq!(s.toolbar_item(), ToolbarItem::GroupBy);
    // A space typed on the tabs is not a search.
    assert_eq!(s.list_options().query, "");
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    assert_eq!(s.keyboard(), KeyboardAt::List);
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn the_filter_is_remembered_across_groupings() {
    let mut s = open();
    focus_show(&mut s);
    for _ in 0..3 {
        press(&mut s, &press_with(Key::ArrowRight, Modifiers::NONE));
    }
    assert_eq!(s.list_options().filter, StateFilter::Only(StatusView::Done));
    s.set_group(GroupBy::Status);
    s.refresh(&[], mine());
    // The status view does not apply it.
    assert!(listed_terminals(&s).contains(&t(3)));
    s.set_group(GroupBy::Workspace);
    s.refresh(&[], mine());
    assert_eq!(s.list_options().filter, StateFilter::Only(StatusView::Done));
    assert_eq!(listed_terminals(&s), [t(4)]);
}

#[test]
fn list_options_survive_close_and_reopen() {
    let mut s = open();
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.set_query("lo");
    let kept = s.list_options();
    let again = OverviewState::new(
        OverviewRequest::Show,
        None,
        &default_bindings(),
        true,
        kept.clone(),
    );
    assert_eq!(again.list_options(), kept);
    assert_eq!(
        kept,
        ListOptions {
            group: GroupBy::Workspace,
            filter: StateFilter::Only(StatusView::Done),
            query: "lo".into(),
            query_cut: false,
        }
    );
}

#[test]
fn status_view_holds_the_selected_row_until_the_selection_moves() {
    let mut s = open_by_status();
    s.select(row_of(&s, 4));
    assert_eq!(heading_of(&s, 4), Some(StatusView::Done));
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Done));
    assert_eq!(s.preview().term(), Some(t(4)));
    s.move_selection(1);
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Idle));
}

#[test]
fn a_changed_grouping_filter_or_query_drops_the_pin() {
    // Status view: pinned under Done, then the grouping changes there and
    // back.
    let mut s = open_by_status();
    s.select(row_of(&s, 4));
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Done));
    s.set_group(GroupBy::Workspace);
    s.refresh(&[], mine());
    s.set_group(GroupBy::Status);
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Idle));
    // And it stays there across a later rebuild.
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Idle));

    // Status view: a query change.
    let mut s = open_by_status();
    s.select(row_of(&s, 4));
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    s.set_query("o");
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Idle));

    // Workspace view under Done: a query change, then a filter change.
    let mut s = open();
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.refresh(&[], mine());
    s.select(row_of(&s, 4));
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(listed_terminals(&s), [t(4)], "pinned against the filter");
    s.set_query("logs");
    s.refresh(&[], mine());
    assert_eq!(listed_terminals(&s), none(), "a query change never pins");

    let mut s = open();
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.refresh(&[], mine());
    s.select(row_of(&s, 4));
    s.set_view(four_is(StatusView::NewOutput));
    s.refresh(&[], mine());
    assert_eq!(listed_terminals(&s), [t(4)]);
    // All lists 4 anyway; back under Done it is not pinned.
    s.set_filter(StateFilter::All);
    s.refresh(&[], mine());
    assert_eq!(s.preview().term(), Some(t(4)));
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.refresh(&[], mine());
    assert_eq!(listed_terminals(&s), none(), "a filter change never pins");
}

#[test]
fn no_match_clears_selection_and_preview() {
    let mut s = open();
    assert_eq!(s.preview().term(), Some(t(1)));
    s.set_query("zzz");
    s.refresh(&[], mine());
    assert_eq!(s.selected_row(), None);
    assert_eq!(s.preview().term(), None);
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: None }]);
    s.set_query("");
    s.refresh(&[], mine());
    assert_eq!(s.selected_row(), s.rows().get(row_of(&s, 1)));
    assert_eq!(s.preview().term(), Some(t(1)));
    assert_eq!(sent(&mut s), vec![ClientMsg::Preview { term: Some(t(1)) }]);
}

#[test]
fn clear_all_sends_mark_all_seen_only_when_clearable() {
    let mut s = open();
    assert!(s.clearable(), "terminal 4 is Done");
    s.clear_all();
    assert_eq!(s.take_effects(), vec![Effect::Send(ClientMsg::MarkAllSeen)]);

    for status in [StatusView::Failed, StatusView::NewOutput] {
        s.set_view(four_is(status));
        assert!(s.clearable(), "{status:?}");
    }
    s.set_view(four_is(StatusView::Idle));
    assert!(!s.clearable());
    s.clear_all();
    assert_eq!(s.take_effects(), vec![]);
}

#[test]
fn single_mode_offers_no_move_to_new_window() {
    use super::RowAction::MoveToNewWindow;
    let actions = |s: &OverviewState| s.menu().map(RowMenu::actions).expect("open").to_vec();
    // Terminal 1 shares its workspace: Window mode offers it, Shift+Enter moves the terminal out.
    let mut s = open();
    s.select(row_of(&s, 1));
    press(&mut s, &press_with(Key::Enter, Modifiers::CTRL));
    assert!(actions(&s).contains(&MoveToNewWindow));
    press(&mut s, &press_with(Key::Escape, Modifiers::NONE));
    press(&mut s, &press_with(Key::Enter, Modifiers::SHIFT));
    assert_eq!(
        sent(&mut s),
        vec![ClientMsg::MoveTerminalToNewWindow {
            term: witty_protocol::TerminalId::from(1)
        }]
    );

    let single = OverviewFacts {
        window_mode: witty_config::WindowMode::Single,
        ..facts()
    };
    let mut s = open();
    s.select(row_of(&s, 1));
    frame_with(&mut s, &[press_with(Key::Enter, Modifiers::CTRL)], single);
    let menu = actions(&s);
    assert!(!menu.contains(&MoveToNewWindow), "{menu:?}");
    frame_with(&mut s, &[press_with(Key::Escape, Modifiers::NONE)], single);
    frame_with(&mut s, &[press_with(Key::Enter, Modifiers::SHIFT)], single);
    assert_eq!(s.take_effects(), vec![], "Shift+Enter does nothing");
}

/// The event for a key as `OVERVIEW_KEYS` writes it ("Shift+Enter", "`PgUp`").
fn listed_key(text: &str) -> Event {
    let mut modifiers = Modifiers::NONE;
    let mut name = text;
    while let Some((m, rest)) = name.split_once('+') {
        match m {
            "Ctrl" => modifiers.ctrl = true,
            "Shift" => modifiers.shift = true,
            "Alt" => modifiers.alt = true,
            other => panic!("unknown modifier {other:?}"),
        }
        name = rest;
    }
    let name = match name {
        "Up" => "ArrowUp",
        "Down" => "ArrowDown",
        "Left" => "ArrowLeft",
        "Right" => "ArrowRight",
        "PgUp" => "PageUp",
        "PgDn" => "PageDown",
        "Esc" => "Escape",
        other => other,
    };
    modifiers.command = modifiers.ctrl;
    press_with(
        Key::from_name(name).unwrap_or_else(|| panic!("no key named {name:?}")),
        modifiers,
    )
}

/// What a key could change in the overlay: its selection, keyboard, folds, menu,
/// dialog and effects (the dialog and effects taken).
fn overlay_state(s: &mut OverviewState) -> String {
    let effects = s.take_effects();
    let dialog = s.take_dialog();
    format!(
        "{:?} {:?} {:?} {:?} {dialog:?} {:?} {effects:?}",
        s.selected_row(),
        s.keyboard(),
        s.toolbar_item(),
        s.menu().is_some(),
        s.folds(),
    )
}

#[test]
fn every_listed_overview_key_does_something() {
    use crate::command::{OVERVIEW_KEYS, WindowFacts};
    for listed in OVERVIEW_KEYS {
        assert!(
            (listed.shown)(&WindowFacts::empty()),
            "Window mode lists {listed:?}"
        );
        for text in listed.keys {
            let mut s = open();
            // The fold keys act on a workspace's section, the rest from the
            // middle of the list.
            let fold = matches!(*text, "Left" | "Right");
            s.select(if fold { 0 } else { row_of(&s, 2) });
            assert_eq!(
                fold,
                matches!(s.selected_row().expect("selected"), Row::Workspace { .. })
            );
            if *text == "Right" {
                press(&mut s, &listed_key("Left"));
            }
            s.refresh(&[], mine());
            s.take_effects();
            let before = overlay_state(&mut s);
            press(&mut s, &listed_key(text));
            assert_ne!(overlay_state(&mut s), before, "{text} does nothing");
        }
    }
}

/// What the pointer did, as the drawing reports it: a click outside the
/// sheet, which the backdrop and (if open) the row menu both see.
fn click_outside() -> Feedback {
    Feedback {
        backdrop: Some(Backdrop::Outside),
        menu: MenuFeedback {
            picked: None,
            clicked_elsewhere: true,
        },
        ..Feedback::default()
    }
}

#[test]
fn feedback_is_applied_in_draw_order() {
    // The backdrop is drawn before the row menu: it sees the menu open and
    // leaves the Overview open; the menu then closes on the click elsewhere.
    let mut s = open();
    press(&mut s, &press_with(Key::Enter, Modifiers::CTRL));
    assert!(s.menu().is_some(), "the row menu opens");
    assert!(s.apply(click_outside(), facts()));
    assert!(s.menu().is_none(), "the row menu stays open");
    assert_eq!(s.take_effects(), vec![], "the click closed the Overview");

    // With a popup open (the Show menu, drawn later) it does nothing.
    let mut s = open();
    let popup = Feedback {
        popup_open: true,
        ..click_outside()
    };
    assert!(!s.apply(popup, facts()));
    assert_eq!(s.take_effects(), vec![]);

    // With neither, it closes the Overview.
    assert!(s.apply(click_outside(), facts()));
    assert_eq!(s.take_effects(), vec![Effect::Close]);
}

#[test]
fn an_empty_feedback_changes_nothing() {
    let mut s = open();
    let rebuilds = s.rebuilds();
    assert!(!s.apply(Feedback::default(), facts()), "a change");
    assert!(!s.refresh(&[], mine()), "a rebuild");
    assert_eq!(s.rebuilds(), rebuilds);
    assert_eq!(s.take_effects(), vec![]);
    assert!(s.menu().is_none());
}

#[test]
fn escape_with_a_query_clears_it_from_group_by_and_from_show() {
    let esc = press_with(Key::Escape, Modifiers::NONE);
    let tab_key = press_with(Key::Tab, Modifiers::NONE);
    for (tabs, item) in [(2, ToolbarItem::GroupBy), (1, ToolbarItem::Show)] {
        let mut s = open();
        press(&mut s, &ctrl_f());
        press(&mut s, &Event::Text("cl".into()));
        for _ in 0..tabs {
            press(&mut s, &tab_key);
        }
        assert_eq!(
            (s.keyboard(), s.toolbar_item()),
            (KeyboardAt::Toolbar, item)
        );
        s.take_effects();
        // The first Escape clears the search and leaves the keyboard where
        // it is; the next closes.
        press(&mut s, &esc);
        assert_eq!(s.list_options().query, "", "{item:?}");
        assert_eq!(s.take_effects(), vec![], "{item:?}");
        assert_eq!(
            (s.keyboard(), s.toolbar_item()),
            (KeyboardAt::Toolbar, item)
        );
        press(&mut s, &esc);
        assert_eq!(s.take_effects(), vec![Effect::Close], "{item:?}");
    }
}

#[test]
fn the_keyboard_leaves_show_when_the_grouping_becomes_status() {
    let mut s = open();
    focus_show(&mut s);
    // The status view has no Show: the keyboard moves to the tabs, where
    // Right groups by workspace again.
    s.set_group(GroupBy::Status);
    assert_eq!(
        (s.keyboard(), s.toolbar_item()),
        (KeyboardAt::Toolbar, ToolbarItem::GroupBy)
    );
    press(&mut s, &press_with(Key::ArrowRight, Modifiers::NONE));
    assert_eq!(s.list_options().group, GroupBy::Workspace);
    assert_eq!(s.list_options().filter, StateFilter::All);
    assert_eq!(s.toolbar_item(), ToolbarItem::GroupBy);
}

#[test]
fn keys_on_an_empty_list_do_nothing() {
    let mut s = open();
    // A search that matches nothing, then back to the list.
    press(&mut s, &ctrl_f());
    press(&mut s, &Event::Text("zzz".into()));
    s.refresh(&[], mine());
    press(&mut s, &press_with(Key::Enter, Modifiers::NONE));
    s.refresh(&[], mine());
    assert_eq!(s.keyboard(), KeyboardAt::List);
    assert_eq!(s.selected_row(), None);
    assert!(!s.rows().iter().any(|r| matches!(r, Row::Terminal { .. })));
    s.take_effects();
    for k in [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Enter,
        Key::Delete,
        Key::Menu,
    ] {
        press(&mut s, &press_with(k, Modifiers::NONE));
        s.refresh(&[], mine());
        assert_eq!(s.selected_row(), None, "{k:?}");
        assert_eq!(s.take_effects(), vec![], "{k:?}");
        assert_eq!(s.take_dialog(), None, "{k:?}");
        assert!(s.menu().is_none(), "{k:?}");
        assert_eq!(s.keyboard(), KeyboardAt::List, "{k:?}");
        assert_eq!(s.list_options().query, "zzz", "{k:?}");
    }
}

#[test]
fn an_input_method_commit_types_only_into_the_search_box_with_the_keys() {
    let mut s = open();
    let query = |s: &OverviewState| s.list_options().query;
    // The keys in the list, then in the preview: the commit is not the box's.
    for to in [KeyboardAt::List, KeyboardAt::Preview] {
        s.move_keyboard(to);
        assert!(!s.searching());
        s.type_commit("你");
        assert_eq!(query(&s), "", "{to:?}");
    }
    s.keyboard_to_toolbar(ToolbarItem::GroupBy);
    s.type_commit("你");
    assert_eq!(query(&s), "", "another toolbar item");
    s.keyboard_to_toolbar(ToolbarItem::Search);
    assert!(s.searching());
    s.type_commit("你a\n");
    assert_eq!(query(&s), "你a", "typed as text, its controls dropped");
}

#[test]
fn right_from_workspaces_opens_messages_and_the_manager_shortcut_opens_manage() {
    for (via_key, opens) in [
        (true, Action::WorkspaceManager),
        (false, Action::AgentMessages),
    ] {
        let mut s = open();
        if via_key {
            press(&mut s, &press_with(Key::E, CTRL_SHIFT));
        } else {
            s.keyboard_to_toolbar(ToolbarItem::GroupBy);
            press(&mut s, &press_with(Key::ArrowRight, Modifiers::NONE));
        }
        assert_eq!(s.take_effects(), vec![Effect::RunAction(opens)]);
    }
}
