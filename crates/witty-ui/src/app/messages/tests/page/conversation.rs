//! The chosen conversation: beside the list or in its place, stopping and allowing it, and its text.

use super::*;

#[test]
fn stop_and_allow_send_the_chosen_pair() {
    let mut app = open(talks(), Vec::new());
    for (label, now) in [("Stop messages", true), ("Allow messages", false)] {
        click_on(&mut app, WIDE, label);
        let sent = ClientMsg::SetPairStopped {
            a: 1,
            b: 2,
            stopped: now,
        };
        assert_eq!(changes(&app), [sent]);
        app.deliver(told(false, Vec::new(), vec![stopped(1, 2)], &kinds()));
    }
}

#[test]
fn an_agent_that_wrote_to_itself_has_no_stop_and_witty_is_left_out() {
    let witty = PartyView {
        id: 0,
        name: WireName::cut("Witty"),
        ..PartyView::default()
    };
    let messages = vec![
        message(1, dashboards(), dashboards(), "A note to myself"),
        message(2, witty, dashboards(), "Your message was not delivered"),
    ];
    let mut app = open(messages, Vec::new());
    assert_eq!(listed(&mut app, WIDE), ["Dashboards ↔ Dashboards"]);
    let shown = texts(&mut app, WIDE);
    assert!(shown.iter().any(|t| t == "A note to myself"));
    assert!(!shown.iter().any(|t| t.starts_with("Stop")), "{shown:?}");
}

#[test]
fn a_conversation_with_the_scratch_terminal_says_so() {
    let map = |id, t| party(id, "Price API", Some(t));
    let messages = vec![
        message(1, dashboards(), map(5, 12), "one"),
        message(2, dashboards(), map(6, 1), "two"),
    ];
    let mut app = open(messages, Vec::new());
    let view = with_scratch(&app, MessagesStateView::On);
    app.overview_view(view);
    let shown = texts(&mut app, WIDE);
    let part = "shop, tab 1 ↔ shop, scratch";
    assert!(shown.iter().any(|t| t.starts_with(part)), "{shown:?}");
}

#[test]
fn one_column_shows_the_list_or_the_conversation() {
    let mut app = open(talks(), vec![asking(1, 2, 1)]);
    let button = "40 units, and no button near a link.";
    assert!(!sheet(&app, NARROW).shows_preview());
    assert_eq!(listed(&mut app, NARROW).len(), 3);
    assert!(!has(&mut app, NARROW, button));
    click_on(&mut app, NARROW, FIRST);
    assert!(has(&mut app, NARROW, button));
    assert!(!has(&mut app, NARROW, THIRD));
    click_on(&mut app, NARROW, "All conversations");
    assert_eq!(listed(&mut app, NARROW).len(), 3);
    // With the keys: Enter opens it, and then goes to who asks.
    events(&mut app, NARROW, vec![press(Key::Enter)]);
    assert!(has(&mut app, NARROW, button));
    assert_eq!(changes(&app), []);
    events(&mut app, NARROW, vec![press(Key::Enter)]);
    assert_eq!(changes(&app).len(), 1);
    assert!(app.overview.is_none());
}

/// Opened with a click in one column, the conversation is beside the list in a wider window, and still open in one.
#[test]
fn the_window_can_change_between_one_column_and_two() {
    let mut app = open(talks(), Vec::new());
    click_on(&mut app, NARROW, SECOND);
    let popup = "The popup needs a shorter title.";
    assert!(has(&mut app, NARROW, popup));
    assert_eq!(listed(&mut app, WIDE), [FIRST, SECOND, THIRD]);
    assert!(has(&mut app, WIDE, popup));
    assert!(has(&mut app, NARROW, popup));
}

/// Selects the first word of `label` with a double click.
fn select_word(app: &mut ClientApp, label: &str) {
    let out = look(app, WIDE);
    let rows = sheet(app, WIDE).list.left() + 290.0;
    let at = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label && t.pos.x > rows => Some(t.pos),
            _ => None,
        })
        .expect("the message beside the list");
    let word = at + vec2(8.0, 6.0);
    events(app, WIDE, vec![Event::PointerMoved(word)]);
    for (down, after) in [(true, 0.1), (false, 0.05), (true, 0.05), (false, 0.05)] {
        let press = FrameIn::new(vec![primary(word, down)]);
        app.frame(press.screen(screen(WIDE.0, WIDE.1)).after(after));
    }
}

#[test]
fn a_messages_text_can_be_selected_and_copied() {
    let copies = [
        // What the window asks egui for on Ctrl+C.
        Event::Copy,
        press_with(Key::C, Modifiers::CTRL | Modifiers::SHIFT),
    ];
    for copy in copies {
        let mut app = open(talks(), Vec::new());
        select_word(&mut app, "How much space does the banner need?");
        let out = events(&mut app, WIDE, vec![copy.clone()]);
        let mut got = copied(&out);
        got.extend(copied(&events(&mut app, WIDE, Vec::new())));
        assert_eq!(got, ["How"], "{copy:?}");
        assert!(is_open(&app));
    }
}

#[test]
fn escape_drops_a_selection_first_and_then_closes_the_sheet() {
    let mut app = open(talks(), Vec::new());
    select_word(&mut app, "How much space does the banner need?");
    events(&mut app, WIDE, vec![press(Key::Escape)]);
    assert!(is_open(&app), "only the selection goes");
    let out = events(&mut app, WIDE, vec![Event::Copy]);
    assert_eq!(copied(&out), [""; 0]);
    look(&mut app, WIDE);
    events(&mut app, WIDE, vec![press(Key::Escape)]);
    assert!(!app.dialog.is_open() && app.overview.is_none());
}

/// A press elsewhere on the sheet drops the selection, as one on the panes does beside a terminal.
#[test]
fn a_press_elsewhere_drops_the_selection() {
    let mut app = open(talks(), Vec::new());
    select_word(&mut app, "How much space does the banner need?");
    click_on(&mut app, WIDE, "Search messages");
    let out = events(&mut app, WIDE, vec![Event::Copy]);
    assert_eq!(copied(&out), [""; 0]);
}

#[test]
fn the_arrows_reach_messages_from_both_sides() {
    // From Workspaces in the Overview's own toolbar.
    let mut app = window(0, 1, MessagesStateView::On);
    app.run(Command::OpenOverview);
    look(&mut app, WIDE);
    let ov = app.overview.as_mut().expect("open");
    ov.select_tab(GroupBy::Workspace);
    let tabs = |app: &mut ClientApp, size| place(app, size, "Messages").center();
    // The tabs hold the keyboard after a click there.
    click_on(&mut app, WIDE, "Workspaces");
    events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
    look(&mut app, WIDE);
    assert!(is_open(&app), "right from Workspaces");
    // The keyboard is still on the tabs there.
    events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
    look(&mut app, WIDE);
    let manage = |app: &ClientApp| matches!(app.dialog.as_ref(), Some(Dialog::WorkspaceManager(_)));
    assert!(manage(&app), "and on to Manage");
    click_on(&mut app, WIDE, "Messages");

    // Messages' and Manage's tabs hold egui's focus.
    for (key, from, open) in [
        (Key::ArrowRight, "Messages", false),
        (Key::ArrowLeft, "Manage", true),
    ] {
        tabs(&mut app, WIDE);
        focus_tab(&mut app, from);
        events(&mut app, WIDE, vec![press(key)]);
        look(&mut app, WIDE);
        assert_eq!(is_open(&app), open, "{key:?} from {from}");
        assert!(app.dialog.is_open());
    }
    focus_tab(&mut app, "Messages");
    events(&mut app, WIDE, vec![press(Key::ArrowLeft)]);
    look(&mut app, WIDE);
    assert!(!app.dialog.is_open(), "left to Workspaces");
    let group = app.overview.as_ref().expect("open").list_options().group;
    assert_eq!(group, GroupBy::Workspace);
}

/// Gives the open page's tab `label` egui's focus, as Tab does.
fn focus_tab(app: &mut ClientApp, label: &str) {
    let at = place(app, WIDE, label).center();
    let id = app.ctx.viewport(|v| {
        let layer = egui::LayerId::new(egui::Order::Foreground, dialog_frame::modal_id());
        v.prev_pass
            .widgets
            .get_layer(layer)
            .filter(|w| w.sense.senses_click() && w.rect.contains(at))
            .last()
            .expect("a tab")
            .id
    });
    app.ctx.memory_mut(|m| m.request_focus(id));
    events(app, WIDE, Vec::new());
}

/// The names take a line of their own where the button leaves them too little of its line.
#[test]
fn names_are_whole_where_the_conversation_is_narrow() {
    let mut app = open(talks(), vec![asking(1, 2, 1)]);
    let out = look(&mut app, LEAST_WIDE);
    let r = sheet(&app, LEAST_WIDE);
    let beside_the_list = r.sheet.left() + 300.0;
    let whole: Vec<&str> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.pos.x > beside_the_list && !t.galley.elided => {
                Some(t.galley.text())
            }
            _ => None,
        })
        .collect();
    assert!(whole.contains(&FIRST), "the heading: {whole:?}");
    assert!(whole.contains(&"Dashboards"), "a sender: {whole:?}");
}

/// Messages scrolled out of the conversation fade into its card, not into the sheet around it.
#[test]
fn messages_fade_into_the_card() {
    let text = "Forty units of clear space.";
    let long = (1..=60).map(|i| message(i, dashboards(), price_api(), text));
    let mut app = open(long.collect(), Vec::new());
    let out = look(&mut app, WIDE);
    let card = app.chrome.card;
    assert_ne!(card, app.chrome.well);
    let beside_the_list = sheet(&app, WIDE).sheet.left() + 300.0;
    let strength = app.ctx.global_style().spacing.scroll.fade.strength;
    let fades: Vec<egui::Color32> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Mesh(m) if m.calc_bounds().left() > beside_the_list => {
                m.vertices.iter().map(|v| v.color).find(|c| c.a() > 0)
            }
            _ => None,
        })
        .collect();
    assert_eq!(fades, [card.gamma_multiply(strength)]);
}
