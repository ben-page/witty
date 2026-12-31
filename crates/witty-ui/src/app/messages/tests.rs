//! The messages beside an agent's terminal through the real `ClientApp`: which page the panel shows, when the window
//! subscribes, what each message shows and does, and the controls for each partner. `list` holds the long feed's
//! tests: what is laid out, and where the list stands as messages arrive. `page` tests the Overview's Messages page.

use std::sync::Arc;

use egui::{Event, FullOutput, OutputCommand, Pos2, Rect, Shape, vec2};
use witty_protocol::{
    AgentMessageView, AgentView, ClientMsg, DeliveryView, MessagesStateView, PairView, PartyView,
    ServerMsg, SplitDir, TerminalView, UndeliveredView, WireName, WireText, WireVec,
};

use super::super::ClientApp;
use super::super::activity_tests::ran_commands;
use super::super::test_support::{
    FrameIn, button, button_in, shapes, split, term, term_view, text,
};
use crate::command::Command;
use crate::system_fonts::SystemFonts;
use crate::test_events::primary;
use crate::test_frame::{FOREIGN, HasForeign};

mod list;
mod page;

const HEADER: &str = "Agent activity";

/// The agent in terminal 1.
fn encounters() -> PartyView {
    party(1, "Encounters", Some(1))
}

fn party(id: u64, name: &str, terminal: Option<u64>) -> PartyView {
    PartyView {
        id,
        name: WireName::cut(name),
        agent: WireName::cut("Claude Code"),
        term: terminal.map(term),
    }
}

/// An agent with a terminal of another tab.
fn level_map() -> PartyView {
    party(2, "Level map", Some(12))
}

fn message(id: u64, from: PartyView, to: PartyView, words: &str) -> AgentMessageView {
    AgentMessageView {
        id,
        from,
        to,
        text: WireText::cut(words),
        at_unix_ms: 1_700_000_000_000 + id * 60_000,
        state: DeliveryView::Read,
    }
}

fn feed(reset: bool, messages: Vec<AgentMessageView>, pairs: Vec<PairView>) -> ServerMsg {
    ServerMsg::AgentMessages {
        reset,
        messages: WireVec::cut(messages),
        dropped: WireVec::default(),
        pairs: WireVec::cut(pairs),
        kinds: WireVec::default(),
    }
}

/// Makes terminal `n` an agent in `state` that wrote or received `count` messages.
fn agent(app: &mut ClientApp, n: u64, count: u32, state: MessagesStateView) {
    let mut view = TerminalView::default();
    view.id = term(n);
    let mut agent = AgentView::default();
    agent.messages.count = count;
    agent.messages.state = state;
    view.agent = Some(agent);
    app.mirror.insert_status(view);
}

/// Terminal 1, an agent in `state` with `commands` commands and `count` messages, above terminal 2, a shell. The
/// panel is closed.
fn window(commands: u64, count: u32, state: MessagesStateView) -> ClientApp {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    app.show(split(SplitDir::Down, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    agent(&mut app, 1, count, state);
    ran_commands(&mut app, commands);
    app.settle();
    app.take_sent();
    app
}

/// [`window`] with its panel open on the Messages page, as an agent without commands opens it.
fn page(state: MessagesStateView) -> ClientApp {
    let mut app = window(0, 1, state);
    app.open_panel(term(1));
    idle(&mut app);
    app
}

/// [`page`] of an agent that takes part, holding `messages`.
fn holding(messages: Vec<AgentMessageView>, pairs: Vec<PairView>) -> ClientApp {
    let mut app = page(MessagesStateView::On);
    app.deliver(feed(true, messages, pairs));
    app.take_sent();
    app
}

/// Two frames with no input, the second's output: what the first changed is drawn.
fn idle(app: &mut ClientApp) -> FullOutput {
    app.frame(FrameIn::idle());
    app.frame(FrameIn::idle())
}

fn click(app: &mut ClientApp, at: Pos2) -> FullOutput {
    app.frame(vec![Event::PointerMoved(at), primary(at, true)]);
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1))
}

/// Clicks the button `label` in terminal 1's panel; the release's frame.
fn click_in_panel(app: &mut ClientApp, label: &str) -> FullOutput {
    let out = idle(app);
    let at = button_in(&out, label, app.panel_rect(term(1))).center();
    click(app, at)
}

/// Whether the frame drew exactly `wanted` in terminal 1's panel.
fn shows(app: &mut ClientApp, wanted: &str) -> bool {
    let out = idle(app);
    let area = app.panel_rect(term(1));
    drawn_in(&out, area).iter().any(|t| t == wanted)
}

/// The texts the frame drew within `area`.
fn drawn_in(out: &FullOutput, area: Rect) -> Vec<String> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if area.contains(t.visual_bounding_rect().center()) => {
                Some(t.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}

/// Every text the frame drew, and where.
fn places(out: &FullOutput) -> Vec<(String, Pos2)> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
            _ => None,
        })
        .collect()
}

/// The subscriptions among what the window sent since the last call.
fn subscriptions(app: &ClientApp) -> Vec<bool> {
    let on = |m: ClientMsg| match m {
        ClientMsg::SubscribeMessages { on } => Some(on),
        _ => None,
    };
    app.take_sent().into_iter().filter_map(on).collect()
}

/// What the window asked the server to change since the last call.
fn asked(app: &ClientApp) -> Vec<ClientMsg> {
    let is_asked = |m: &ClientMsg| {
        matches!(
            m,
            ClientMsg::SetPairStopped { .. }
                | ClientMsg::DiscardMessage { .. }
                | ClientMsg::SetTerminalMessages { .. }
                | ClientMsg::Reveal { .. }
        )
    };
    app.take_sent().into_iter().filter(is_asked).collect()
}

fn stopped(a: u64, b: u64) -> PairView {
    PairView {
        a,
        b,
        stopped: true,
        asking: None,
        without_user: None,
    }
}

fn asking(a: u64, b: u64, terminal: u64) -> PairView {
    PairView {
        a,
        b,
        stopped: false,
        asking: Some(term(terminal)),
        without_user: Some(6),
    }
}

#[test]
fn the_header_switches_pages() {
    let mut app = window(2, 1, MessagesStateView::On);
    app.open_panel(term(1));
    assert!(shows(&mut app, "cargo test 1"), "it opens on the commands");
    assert!(
        !shows(&mut app, HEADER),
        "the switch takes the title's place"
    );

    click_in_panel(&mut app, "Messages");
    app.deliver(feed(
        true,
        vec![message(1, encounters(), level_map(), "How big?")],
        Vec::new(),
    ));
    assert!(shows(&mut app, "How big?"));
    assert!(!shows(&mut app, "cargo test 1"));

    click_in_panel(&mut app, "Commands");
    assert!(shows(&mut app, "cargo test 1"));
    assert!(!shows(&mut app, "How big?"));
}

#[test]
fn each_terminal_keeps_its_page() {
    let mut app = window(2, 1, MessagesStateView::On);
    app.open_panel(term(1));
    click_in_panel(&mut app, "Messages");
    // Closed and opened again.
    app.open_panel(term(1));
    idle(&mut app);
    app.open_panel(term(1));
    assert!(shows(&mut app, "Loading…"));
    assert!(!shows(&mut app, "cargo test 1"));
}

/// An agent of a kind with messages off, and a shell, keep the panel they had, and the server hears nothing.
#[test]
fn without_messages_nothing_changes() {
    let mut app = window(2, 3, MessagesStateView::Off);
    let out = app.frame(FrameIn::idle());
    text(&out, "2 commands");
    app.open_panel(term(1));
    app.run(Command::ToggleActivityPanel(term(2)));
    let out = idle(&mut app);
    for n in [1, 2] {
        let area = app.panel_rect(term(n));
        let drawn = drawn_in(&out, area);
        assert!(drawn.iter().any(|t| t == HEADER), "{n}: {drawn:?}");
        assert!(!drawn.iter().any(|t| t == "Messages"), "{n}: {drawn:?}");
    }
    assert_eq!(subscriptions(&app), [false; 0]);
}

#[test]
fn an_agent_with_messages_and_no_commands_can_open_its_panel() {
    let mut app = window(0, 2, MessagesStateView::On);
    let out = app.frame(FrameIn::idle());
    let pill = button(&out, "2 messages").center();
    click(&mut app, pill);
    app.relayout();
    assert!(app.activity_panel_open(term(1)));
    assert!(shows(&mut app, "Loading…"), "it opens on the messages");
}

#[test]
fn what_arrives_never_switches_the_page() {
    // Commands, and then the first message.
    let mut app = window(1, 0, MessagesStateView::On);
    app.open_panel(term(1));
    idle(&mut app);
    agent(&mut app, 1, 1, MessagesStateView::On);
    assert!(shows(&mut app, "cargo test 1"));
    // Messages, and then the first command.
    let mut app = page(MessagesStateView::On);
    ran_commands(&mut app, 1);
    assert!(!shows(&mut app, "cargo test 1"));
    text(&idle(&mut app), "1 command · 1 message");
}

#[test]
fn the_window_subscribes_only_while_a_messages_page_shows() {
    let mut app = window(1, 1, MessagesStateView::On);
    app.open_panel(term(1));
    idle(&mut app);
    assert_eq!(subscriptions(&app), [false; 0], "the commands need no feed");
    click_in_panel(&mut app, "Messages");
    idle(&mut app);
    assert_eq!(subscriptions(&app), [true], "once");

    let hello = || vec![message(1, encounters(), level_map(), "Hello")];
    app.deliver(feed(true, hello(), Vec::new()));
    assert!(shows(&mut app, "Hello"));
    click_in_panel(&mut app, "Commands");
    idle(&mut app);
    assert_eq!(subscriptions(&app), [false]);
    // What was on its way is of no use, and the next page starts anew.
    app.deliver(feed(false, hello(), Vec::new()));
    click_in_panel(&mut app, "Messages");
    assert!(shows(&mut app, "Loading…"));
    assert_eq!(subscriptions(&app), [true]);

    // Closing the panel ends it too.
    app.open_panel(term(1));
    idle(&mut app);
    assert_eq!(subscriptions(&app), [false]);
}

#[test]
fn a_new_connection_is_subscribed_again() {
    let mut app = holding(
        vec![message(1, encounters(), level_map(), "Hello")],
        Vec::new(),
    );
    let peer = app.reconnect();
    app.drain();
    app.show(split(SplitDir::Down, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    agent(&mut app, 1, 1, MessagesStateView::On);
    app.relayout();
    assert!(shows(&mut app, "Loading…"), "the old feed is gone");
    let subscribed = peer.sent();
    let on = ClientMsg::SubscribeMessages { on: true };
    assert_eq!(subscribed.iter().filter(|m| **m == on).count(), 1);
}

#[test]
fn a_message_shows_its_whole_text_wrapped_and_selectable() {
    let words = "How much floor does the ambush need clear? I have it at 36 tiles.\n\n\
                 The west hall gives you 44, with cover on two sides and no pillar near a door.";
    let mut app = holding(
        vec![
            message(1, encounters(), level_map(), words),
            message(2, level_map(), encounters(), "40 tiles"),
        ],
        Vec::new(),
    );
    let out = idle(&mut app);
    let (galley, rect) = text(&out, words);
    assert!(galley.rows.len() > 4, "{} rows", galley.rows.len());
    assert!(app.panel_rect(term(1)).contains_rect(rect), "{rect:?}");
    for part in ["To Level map", "From Level map", "Read"] {
        text(&out, part);
    }

    // A drag over the first word selects it, and Copy copies it.
    let from = rect.min + vec2(1.0, 6.0);
    let to = rect.min
        + galley
            .pos_from_cursor(egui::text::CCursor::new(3))
            .min
            .to_vec2()
        + vec2(0.5, 6.0);
    app.frame(vec![Event::PointerMoved(from), primary(from, true)]);
    app.frame(vec![Event::PointerMoved(to)]);
    app.frame(vec![primary(to, false)]);
    assert!(app.window_facts().has_selection);
    app.run(Command::Copy);
    assert_eq!(copied(&app.frame(FrameIn::idle())), ["How"]);
}

/// The texts `out` copied to the clipboard.
fn copied(out: &FullOutput) -> Vec<String> {
    let text = |c: &OutputCommand| match c {
        OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    };
    out.platform_output
        .commands
        .iter()
        .filter_map(text)
        .collect()
}

#[test]
fn stop_and_allow_send_the_pair() {
    // Another agent of the same name, which wrote to this one, and Witty.
    let twin = party(5, "Level map", None);
    let witty = party(0, "Witty", None);
    let messages = || {
        vec![
            message(1, encounters(), level_map(), "one"),
            message(2, twin.clone(), encounters(), "two"),
            message(3, witty.clone(), encounters(), "three"),
        ]
    };
    let mut app = holding(messages(), Vec::new());
    let out = idle(&mut app);
    let buttons = drawn_in(&out, app.panel_rect(term(1)));
    let stops = |t: &&String| t.starts_with("Stop messages");
    assert_eq!(buttons.iter().filter(stops).count(), 2, "{buttons:?}");
    click_in_panel(&mut app, "Stop messages with Level map");
    let set = |b, stopped| ClientMsg::SetPairStopped { a: 1, b, stopped };
    assert_eq!(asked(&app), [set(2, true)]);

    app.deliver(feed(true, messages(), vec![stopped(1, 2)]));
    click_in_panel(&mut app, "Allow messages with Level map");
    assert_eq!(asked(&app), [set(2, false)]);
    // The other of that name still can be stopped.
    click_in_panel(&mut app, "Stop messages with Level map");
    assert_eq!(asked(&app), [set(5, true)]);
}

#[test]
fn discard_shows_only_on_an_unread_message() {
    let failed = DeliveryView::Failed(UndeliveredView::Closed);
    for (state, unread) in [
        (DeliveryView::NotSent, false),
        (DeliveryView::Waiting, true),
        (DeliveryView::Notified, true),
        (DeliveryView::Read, false),
        (failed, false),
    ] {
        let mut m = message(7, encounters(), level_map(), "Hello");
        m.state = state.clone();
        let mut app = holding(vec![m], Vec::new());
        assert_eq!(shows(&mut app, "Discard"), unread, "{state:?}");
        if !unread {
            continue;
        }
        // The pointer on the message, or on the button, moves nothing.
        let at = places(&idle(&mut app));
        for over in ["Hello", "Discard"] {
            let over = text(&idle(&mut app), over).1.center();
            app.frame(vec![Event::PointerMoved(over)]);
            assert_eq!(places(&idle(&mut app)), at);
        }
        click_in_panel(&mut app, "Discard");
        assert_eq!(asked(&app), [ClientMsg::DiscardMessage { id: 7 }]);
    }
}

#[test]
fn a_question_shows_no_answer_button() {
    let mut held = message(1, encounters(), level_map(), "Which doors close?");
    held.state = DeliveryView::NotSent;
    // Asked in this terminal: the words say where, and nothing here answers or stops.
    let mut app = holding(vec![held.clone()], vec![asking(1, 2, 1)]);
    assert!(shows(&mut app, "Not sent yet"));
    let out = idle(&mut app);
    let drawn = drawn_in(&out, app.panel_rect(term(1)));
    assert!(drawn.iter().any(|t| t.contains("Answer")), "{drawn:?}");
    for word in ["Yes", "No", "Stop", "Allow", "Go"] {
        assert!(
            !drawn.iter().any(|t| t.split(' ').next() == Some(word)),
            "{word}: {drawn:?}"
        );
    }

    // Asked in the other's terminal: one action goes there.
    let mut app = holding(vec![held], vec![asking(1, 2, 12)]);
    assert!(!shows(&mut app, "Stop messages with Level map"));
    click_in_panel(&mut app, "Go to Level map");
    // It waits for the desktop's leave to raise the other window. A second click sends the first at once.
    click_in_panel(&mut app, "Go to Level map");
    let reveal = ClientMsg::Reveal {
        term: term(12),
        activation_token: None,
    };
    assert!(asked(&app).contains(&reveal));
}

/// Everything drawn outside the panel, and the sizes asked for, are the same on both pages.
#[test]
fn switching_pages_moves_nothing_outside_the_panel() {
    let mut app = window(2, 1, MessagesStateView::On);
    app.open_panel(term(1));
    let outside = |app: &mut ClientApp| {
        // Off the panel, so nothing is hovered on either page.
        app.move_to(app.pane_rects(term(2)).0.center());
        let out = idle(app);
        let area = app.panel_rect(term(1));
        let kept: Vec<String> = out
            .shapes
            .iter()
            .map(|s| s.shape.visual_bounding_rect())
            .filter(|r| r.is_finite() && !area.contains_rect(*r))
            .map(|r| format!("{r:?}"))
            .collect();
        (kept, area, app.pane_rects(term(1)), app.pane_rects(term(2)))
    };
    let commands = outside(&mut app);
    let header = |app: &mut ClientApp| {
        let out = idle(app);
        let area = app.panel_rect(term(1));
        ["Commands", "Messages", "×"].map(|b| button_in(&out, b, area))
    };
    let at = header(&mut app);
    click_in_panel(&mut app, "Messages");
    app.take_sent();
    assert_eq!(outside(&mut app), commands);
    assert_eq!(header(&mut app), at, "nor does the header move");
    let resized = |m: &ClientMsg| matches!(m, ClientMsg::Resize { .. });
    assert!(!app.take_sent().iter().any(resized));
}

#[test]
fn an_agent_that_needs_a_restart_shows_the_command_to_copy() {
    let command = "claude --resume 7f3a-41";
    for (other_tab, words) in [
        (false, "Exit this agent, then run this in the same tab:"),
        (true, "Close this agent, then run this in another tab:"),
    ] {
        let mut app = page(MessagesStateView::NeedsRestart {
            command: WireText::cut(command),
            other_tab,
        });
        let out = idle(&mut app);
        let drawn = drawn_in(&out, app.panel_rect(term(1)));
        assert!(drawn.iter().any(|t| t == command), "{drawn:?}");
        assert!(drawn.iter().any(|t| t == words), "{drawn:?}");
        let out = click_in_panel(&mut app, "Copy command");
        let mut got = copied(&out);
        got.extend(copied(&app.frame(FrameIn::idle())));
        assert_eq!(got, [command]);
    }
}

#[test]
fn an_agent_that_cannot_take_part_yet_says_why() {
    let why = "Witty does not know its session yet.";
    let mut app = page(MessagesStateView::NotYet {
        why: WireText::cut(why),
    });
    assert!(shows(&mut app, why));
    app.deliver(feed(true, Vec::new(), Vec::new()));
    assert!(shows(&mut app, "No messages yet."), "under the note");
}

#[test]
fn messages_are_turned_off_and_on_here() {
    let set = |on| ClientMsg::SetTerminalMessages { term: term(1), on };
    let hello = vec![message(1, encounters(), level_map(), "Hello")];
    let mut app = holding(hello, Vec::new());
    click_in_panel(&mut app, "Turn off messages here");
    assert_eq!(asked(&app), [set(false)]);

    agent(&mut app, 1, 1, MessagesStateView::TurnedOff);
    assert!(shows(&mut app, "Messages are off in this terminal."));
    assert!(shows(&mut app, "Hello"), "what was said stays readable");
    click_in_panel(&mut app, "Turn on messages here");
    assert_eq!(asked(&app), [set(true)]);
}

/// Every control has a name and can be given the focus through accessibility.
#[test]
fn every_control_is_named_and_can_take_the_focus() {
    let mut m = message(7, encounters(), level_map(), "Hello");
    m.state = DeliveryView::Waiting;
    let mut app = holding(vec![m], Vec::new());
    app.ctx.enable_accesskit();
    let out = idle(&mut app);
    let update = out.platform_output.accesskit_update.as_ref();
    let nodes = &update.expect("accesskit is on").nodes;
    for label in [
        "Commands",
        "Messages",
        "Discard the message to Level map",
        "Stop messages with Level map",
        "Turn off messages here",
    ] {
        let node = nodes.iter().find(|(_, n)| n.label() == Some(label));
        let (_, node) = node.unwrap_or_else(|| panic!("no {label:?}"));
        assert!(
            node.supports_action(egui::accesskit::Action::Focus),
            "{label:?} takes the focus"
        );
    }
    let read = "To Level map";
    assert!(
        nodes.iter().any(|(_, n)| n
            .value()
            .is_some_and(|l| l.starts_with(read) && l.ends_with("Waiting"))),
        "a message says who, when and how far"
    );
}

/// At the narrowest panel, the header, the notes and the buttons stay inside it and clear of the close button.
#[test]
fn the_narrowest_panel_holds_its_texts() {
    let restart = MessagesStateView::NeedsRestart {
        command: WireText::cut("claude --resume 7f3a41c2-90de-4b52-a1c7-0d7b5e2f6a11"),
        other_tab: true,
    };
    let long = party(3, "Balance the loot tables for the third act", Some(13));
    let mut waiting = message(
        1,
        encounters(),
        long,
        "A key in the vault, and one more row.",
    );
    waiting.state = DeliveryView::Waiting;
    let mut failed = message(2, encounters(), level_map(), "Which hall is widest?");
    failed.state = DeliveryView::Failed(UndeliveredView::NotAllowed);
    for state in [MessagesStateView::On, MessagesStateView::TurnedOff, restart] {
        let mut app = window(0, 2, state);
        app.settings.get_mut().activity_panel.width_px = 160.0;
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.open_panel(term(1));
        idle(&mut app);
        app.deliver(feed(
            true,
            vec![waiting.clone(), failed.clone()],
            Vec::new(),
        ));
        let out = idle(&mut app);
        let panel = app.panel_rect(term(1));
        let texts: Vec<(&str, Rect)> = shapes(&out)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Text(t) => Some((t.galley.text(), t.visual_bounding_rect())),
                _ => None,
            })
            .filter(|(_, r)| r.is_finite() && panel.contains(r.left_center()))
            .collect();
        assert!(texts.len() > 5, "{texts:?}");
        for (text, r) in &texts {
            assert!(
                r.right() <= panel.right(),
                "{text:?} ends at {r:?} in {panel:?}"
            );
        }
        let messages = button_in(&out, "Messages", panel);
        assert!(messages.right() <= button_in(&out, "×", panel).left());
    }
}

/// Whether the panel of terminal 1 shows `wanted` after its layout follows what changed.
fn shows_now(app: &mut ClientApp, wanted: &str) -> bool {
    app.relayout();
    shows(app, wanted)
}

/// A page nobody picked is worked out anew each time the panel opens by itself.
#[test]
fn a_page_nobody_picked_goes_when_the_panel_closes_by_itself() {
    // One message opens the panel, another session in the terminal closes it, and its commands open it again.
    let mut app = window(0, 0, MessagesStateView::On);
    app.open_panel(term(1));
    assert_eq!(app.mirror.panels(), [], "nothing to show yet");
    agent(&mut app, 1, 1, MessagesStateView::On);
    assert!(shows_now(&mut app, "Loading…"));
    agent(&mut app, 1, 0, MessagesStateView::On);
    app.relayout();
    idle(&mut app);
    assert_eq!(app.mirror.panels(), []);
    subscriptions(&app);
    ran_commands(&mut app, 2);
    assert!(shows_now(&mut app, "cargo test 1"));
    assert_eq!(subscriptions(&app), [false; 0]);
}

/// The same with commands first: then only a message, and the panel opens on it.
#[test]
fn a_page_nobody_picked_goes_when_the_commands_go() {
    let mut app = window(0, 0, MessagesStateView::On);
    app.open_panel(term(1));
    ran_commands(&mut app, 2);
    assert!(shows_now(&mut app, "cargo test 1"));
    ran_commands(&mut app, 0);
    app.relayout();
    idle(&mut app);
    assert_eq!(app.mirror.panels(), []);
    agent(&mut app, 1, 1, MessagesStateView::On);
    assert!(shows_now(&mut app, "Loading…"));
}

/// A picked page outlasts the same.
#[test]
fn a_picked_page_stays_when_the_panel_closes_by_itself() {
    let mut app = window(2, 1, MessagesStateView::On);
    app.open_panel(term(1));
    click_in_panel(&mut app, "Messages");
    ran_commands(&mut app, 0);
    agent(&mut app, 1, 0, MessagesStateView::On);
    app.relayout();
    idle(&mut app);
    assert_eq!(app.mirror.panels(), []);
    ran_commands(&mut app, 2);
    assert!(shows_now(&mut app, "Loading…"));
}

/// Terminal 1's panel on its Messages page, `width` points wide.
fn page_of_width(width: f32, state: MessagesStateView) -> ClientApp {
    let mut app = window(0, 1, state);
    app.settings.get_mut().activity_panel.width_px = width;
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.open_panel(term(1));
    idle(&mut app);
    app
}

/// "Stop <name>" would read as stopping the agent. Where the whole does not fit, the name has a line of its own.
#[test]
fn a_button_that_stops_messages_says_messages() {
    let name = "Balance the loot tables for the third act of the game";
    let hello = || message(1, encounters(), party(3, name, Some(13)), "Hello");
    for width in [160.0, 360.0] {
        for stop in [true, false] {
            let mut app = page_of_width(width, MessagesStateView::On);
            app.ctx.enable_accesskit();
            let pairs = if stop { vec![] } else { vec![stopped(1, 3)] };
            app.deliver(feed(true, vec![hello()], pairs));
            let out = idle(&mut app);
            let panel = app.panel_rect(term(1));
            let label = if stop {
                "Stop messages"
            } else {
                "Allow messages"
            };
            let button = button_in(&out, label, panel);
            let above = shapes(&out).into_iter().any(|s| match s {
                Shape::Text(t) => {
                    let at = t.visual_bounding_rect();
                    t.galley.text().starts_with("Balance") && at.bottom() <= button.top()
                }
                _ => false,
            });
            assert!(above, "{width}: the name is above its button");
            let update = out.platform_output.accesskit_update.as_ref();
            let whole = format!("{label} with {name}");
            let nodes = &update.expect("accesskit is on").nodes;
            assert!(nodes.iter().any(|(_, n)| n.label() == Some(&whole)));
            app.take_sent();
            click_in_panel(&mut app, label);
            let stopped = stop;
            assert_eq!(
                asked(&app),
                [ClientMsg::SetPairStopped {
                    a: 1,
                    b: 3,
                    stopped
                }]
            );
        }
    }
    let mut app = page_of_width(160.0, MessagesStateView::On);
    assert!(shows(&mut app, "Turn off messages"));
    let mut app = page_of_width(160.0, MessagesStateView::TurnedOff);
    assert!(shows(&mut app, "Turn on messages"));
}

/// Two parties that turned out to be one leave messages from an agent to itself.
#[test]
fn an_agent_is_no_partner_of_itself() {
    let mut app = holding(
        vec![message(1, encounters(), encounters(), "Hello")],
        Vec::new(),
    );
    let out = idle(&mut app);
    let drawn = drawn_in(&out, app.panel_rect(term(1)));
    assert!(drawn.iter().any(|t| t == "Hello"), "{drawn:?}");
    assert!(!drawn.iter().any(|t| t.contains("Stop")), "{drawn:?}");
}

/// Makes terminal 1's pane `height` points high.
fn lower(app: &mut ClientApp, height: f32) {
    let sep = app.mirror.separators()[0];
    let both: f32 = app.mirror.split_rects().iter().map(|(_, r)| r.h).sum();
    app.mirror.set_ratio(&sep, height / both);
    idle(app);
    let got = app.panel_rect(term(1)).height();
    assert!((got - height).abs() < 0.5, "{got} for {height}");
}

/// The texts drawn that start with `start`, each with where it is and where it is cut.
fn drawn_as(out: &FullOutput, start: &str) -> Vec<(Rect, Rect)> {
    let at = |s: &egui::epaint::ClippedShape| match &s.shape {
        Shape::Text(t) if t.galley.text().starts_with(start) => {
            Some((t.galley.rect.translate(t.pos.to_vec2()), s.clip_rect))
        }
        _ => None,
    };
    out.shapes.iter().filter_map(at).collect()
}

/// `n` messages of four lines, each to another agent.
fn four_lines_to(n: u64) -> Vec<AgentMessageView> {
    (1..=n)
        .map(|i| {
            let to = party(10 + i, &format!("Agent {i}"), None);
            message(
                i,
                encounters(),
                to,
                &format!("message {i}\nand\nthree\nmore"),
            )
        })
        .collect()
}

fn restart() -> MessagesStateView {
    MessagesStateView::NeedsRestart {
        command: WireText::cut("claude --resume 7f3a41c2-90de-4b52-a1c7-0d7b5e2f6a11"),
        other_tab: true,
    }
}

/// The messages end above the partners' lines and those above the switch, however low the pane, and the newest message
/// scrolls clear of them.
#[test]
fn in_a_low_pane_no_part_covers_the_next() {
    for width in [360.0, 160.0] {
        for state in [MessagesStateView::On, restart()] {
            for height in [180.0, 159.0, 144.0] {
                let of = format!("{width} x {height}, {state:?}");
                let mut app = page_of_width(width, state.clone());
                lower(&mut app, height);
                app.deliver(feed(true, four_lines_to(4), Vec::new()));
                // Down to the end: where the page scrolls as a whole, not all is in view at once.
                let (mut clear, mut both) = (false, false);
                for _ in 0..12 {
                    let out = idle(&mut app);
                    let message = drawn_as(&out, "message 4");
                    let partners = drawn_as(&out, "Stop messages");
                    if let (Some((message, list)), Some((_, partners))) =
                        (message.first(), partners.first())
                    {
                        both = true;
                        assert!(
                            list.bottom() <= partners.top(),
                            "{of}: {list:?} {partners:?}"
                        );
                        clear |= list.is_positive() && message.bottom() <= list.bottom() + 0.5;
                    }
                    let turn = drawn_as(&out, "Turn off messages");
                    if let (Some((turn, _)), Some((_, partners))) = (turn.first(), partners.first())
                    {
                        assert!(
                            partners.bottom() <= turn.top(),
                            "{of}: {partners:?} {turn:?}"
                        );
                    }
                    list::wheel(&mut app, -20.0);
                }
                assert!(
                    both && clear,
                    "{of}: the newest message ends above the partners"
                );
            }
        }
    }
}

/// Where the page is lower than its foot, it scrolls under the header; where there is no room under the header, the
/// header scrolls with it.
#[test]
fn in_a_very_low_pane_the_header_is_free_and_the_rest_scrolls() {
    let why = WireText::cut("Witty does not know its session yet.");
    let not_yet = MessagesStateView::NotYet { why };
    for (state, label) in [
        (MessagesStateView::TurnedOff, "Turn on messages"),
        (MessagesStateView::On, "Turn off messages"),
        (not_yet, "Turn off messages"),
        (restart(), "Copy command"),
    ] {
        for (width, height) in [(160.0, 120.0), (160.0, 72.0), (160.0, 37.0), (360.0, 72.0)] {
            let label = match label {
                "Turn off messages" if width > 200.0 => "Turn off messages here",
                "Turn on messages" if width > 200.0 => "Turn on messages here",
                label => label,
            };
            let of = format!("{width} x {height}, {state:?}");
            let mut app = page_of_width(width, state.clone());
            lower(&mut app, height);
            app.deliver(feed(true, four_lines_to(3), Vec::new()));
            let out = idle(&mut app);
            let header = drawn_as(&out, "Commands")[0].0;
            for s in &out.shapes {
                let Shape::Text(t) = &s.shape else { continue };
                let text = t.galley.text();
                let seen = t.visual_bounding_rect().intersect(s.clip_rect);
                let covers = seen.is_positive() && seen.intersects(header);
                assert!(!covers || text == "Commands", "{of}: {text:?} at {seen:?}");
            }
            let panel = app.panel_rect(term(1));
            let [switch, close] = ["Messages", "×"].map(|b| button_in(&out, b, panel));
            assert!(switch.right() < close.left(), "{of}: {switch:?} {close:?}");
            // The switch works.
            click_in_panel(&mut app, "Commands");
            let page = app.mirror.panel_page(term(1));
            assert_eq!(page, crate::messages::PanelPage::Commands, "{of}");
            click_in_panel(&mut app, "Messages");
            app.deliver(feed(true, four_lines_to(3), Vec::new()));

            // The note is at the top, the switch that turns messages off at the bottom.
            let mut seen = false;
            for _ in 0..40 {
                let out = idle(&mut app);
                let whole = |&(at, clip): &(Rect, Rect)| clip.expand(0.5).contains_rect(at);
                // The first is the button's own; its tooltip may come after it.
                seen = drawn_as(&out, label).first().is_some_and(whole);
                if seen {
                    break;
                }
                let under = app.panel_rect(term(1)).center_bottom() - vec2(0.0, 10.0);
                list::wheel_at(&mut app, under, -10.0);
            }
            assert!(seen, "{of}: {label:?} scrolls into view");
            app.take_sent();
            let out = click_in_panel(&mut app, label);
            let mut got = copied(&out);
            got.extend(copied(&idle(&mut app)));
            assert!(asked(&app).len() + got.len() > 0, "{of}: a click works");
        }
    }
}

/// The lines' heights are measured again when a font arrives, though the text style names the same one.
#[test]
fn partners_lines_take_the_height_of_a_new_font() {
    let provider = || SystemFonts::ready_with(Arc::new(HasForeign { scale: 4.0 }));
    let show = |fonts| {
        let mut app = page_of_width(360.0, MessagesStateView::On);
        app.system_fonts = fonts;
        let name = FOREIGN.repeat(30);
        let to = |id| party(id, &name, None);
        let messages = (2..=3).map(|id| message(id, encounters(), to(id), "Hello"));
        let pairs = vec![asking(1, 2, 1)];
        app.deliver(feed(true, messages.collect(), pairs));
        idle(&mut app);
        app
    };
    let lines = |app: &mut ClientApp| {
        let out = idle(app);
        [
            drawn_as(&out, "This agent asks"),
            drawn_as(&out, "Stop messages"),
        ]
        .concat()
    };
    let mut app = show(SystemFonts::none());
    let before = lines(&mut app);
    app.system_fonts = provider();
    let after = lines(&mut app);
    let want = lines(&mut show(provider()));
    let high = |lines: &[(Rect, Rect)]| lines[0].0.height();
    assert!(high(&before) < high(&want), "more rows in the larger font");
    assert_eq!(after, want);
}

/// In a low, narrow pane the note is higher than the page: it scrolls, so its button can be reached.
#[test]
fn a_note_scrolls_in_a_low_pane() {
    let command = "claude --resume 7f3a41c2-90de-4b52-a1c7-0d7b5e2f6a11";
    let mut app = page_of_width(
        160.0,
        MessagesStateView::NeedsRestart {
            command: WireText::cut(command),
            other_tab: true,
        },
    );
    lower(&mut app, 180.0);
    let panel = app.panel_rect(term(1));
    list::wheel(&mut app, -500.0);
    let out = idle(&mut app);
    let button = button_in(&out, "Copy command", panel);
    let clip = out
        .shapes
        .iter()
        .find(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Copy command"))
        .map(|s| s.clip_rect)
        .expect("drawn");
    assert!(
        clip.expand(0.5).contains_rect(button),
        "{button:?} in {clip:?}"
    );
    let out = click_in_panel(&mut app, "Copy command");
    let mut got = copied(&out);
    got.extend(copied(&app.frame(FrameIn::idle())));
    assert_eq!(got, [command]);
}

#[test]
fn a_panel_on_its_commands_keeps_no_list_of_messages() {
    let mut app = window(1, 1, MessagesStateView::On);
    app.open_panel(term(1));
    idle(&mut app);
    assert_eq!(app.messages.pages.len(), 0);
    click_in_panel(&mut app, "Messages");
    idle(&mut app);
    assert_eq!(app.messages.pages.len(), 1);
}
