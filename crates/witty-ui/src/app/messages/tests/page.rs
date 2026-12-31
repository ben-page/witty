//! The Overview's Messages page through whole frames: its tab, the list of conversations and its search, the chosen
//! conversation with what the user can do about it, the switches in the footer, and the keys. `turning_on` tests the
//! question that a switch calls up.

mod turning_on;

use egui::{Key, Modifiers, ViewportCommand, ViewportId};
use witty_platform::conformance::allocations;
use witty_protocol::{
    AttachTo, KindChangeView, KindView, OverviewTab, OverviewTerminal, OverviewView,
    OverviewWorkspace, TabId, WindowId, WorkspaceId,
};

use super::super::super::empty_window::EmptyWindow;
use super::super::super::test_support::window as screen;
use super::super::super::{Dialog, dialog_frame};
use super::*;
use crate::overview::{GroupBy, frame};
use crate::test_events::{commit, preedit, press, press_with, text as typed};
use crate::test_frame::{isolated, settled_costs};

/// What the server says about a Codex terminal that shows no session: the longest reason a row has.
const NO_SESSION: &str = "Witty can't tell which session this is. It may be new, or its name is long or not unique. \
                          Messages wait until it can; /rename to a short, unique name helps.";

/// A window with room for the list and a conversation beside it.
const WIDE: (f32, f32) = (1200.0, 800.0);
/// One that has room for one column.
const NARROW: (f32, f32) = (380.0, 700.0);

fn storyteller() -> PartyView {
    party(3, "Storyteller", Some(13))
}

/// Three conversations, the newest between `Encounters` and `Level map`.
fn talks() -> Vec<AgentMessageView> {
    let mut messages = vec![
        message(1, storyteller(), encounters(), "Two waves, then the boss."),
        message(
            2,
            level_map(),
            storyteller(),
            "The vault needs a second way out.",
        ),
        message(
            3,
            encounters(),
            level_map(),
            "How much floor does the ambush need?",
        ),
        message(
            4,
            level_map(),
            encounters(),
            "40 tiles, and no pillar near a door.",
        ),
        message(
            5,
            encounters(),
            level_map(),
            "Which doors close when the fight starts?",
        ),
    ];
    messages[1].state = DeliveryView::Waiting;
    messages
}

fn kind(adapter: &str, name: &str, on: bool) -> KindView {
    KindView {
        adapter: WireText::cut(adapter),
        name: WireName::cut(name),
        on,
        change: None,
    }
}

/// The feed with `kinds`; the pairs always come whole.
fn told(
    reset: bool,
    messages: Vec<AgentMessageView>,
    pairs: Vec<PairView>,
    kinds: &[KindView],
) -> ServerMsg {
    ServerMsg::AgentMessages {
        reset,
        messages: WireVec::cut(messages),
        dropped: WireVec::default(),
        pairs: WireVec::cut(pairs),
        kinds: WireVec::cut(kinds.to_vec()),
    }
}

fn kinds() -> Vec<KindView> {
    vec![
        kind("claude-code", "Claude Code", true),
        kind("codex", "Codex", false),
    ]
}

/// A workspace whose tabs each hold one agent: (terminal, title, how it takes part).
fn workspace(
    app: &ClientApp,
    name: &str,
    agents: &[(u64, &str, MessagesStateView)],
) -> OverviewWorkspace {
    let mut ws = OverviewWorkspace::default();
    ws.name = WireName::cut(name);
    match app.mirror.workspace() {
        Some(own) if name == "game" => {
            ws.id = own.id;
            ws.window = Some(WindowId::from(1));
        }
        _ => ws.id = WorkspaceId::from(99),
    }
    let tabs = agents.iter().map(|(n, title, state)| {
        let mut agent = AgentView::default();
        agent.name = WireName::cut("Claude Code");
        agent.messages.state = state.clone();
        let mut terminal = OverviewTerminal::default();
        terminal.view.id = term(*n);
        terminal.view.agent = Some(agent);
        terminal.view.title = WireName::cut(*title);
        let mut tab = OverviewTab::default();
        tab.id = TabId::from(100 + n);
        tab.title = WireName::cut(*title);
        tab.terminals = [terminal].into();
        tab
    });
    ws.tabs = WireVec::cut(tabs.collect());
    ws
}

fn all_on(app: &ClientApp) -> OverviewView {
    let on = MessagesStateView::On;
    let agents = [
        (1, "Encounters", on.clone()),
        (12, "Level map", on.clone()),
        (13, "Storyteller", on),
    ];
    let mut view = OverviewView::default();
    view.workspaces = [workspace(app, "game", &agents)].into();
    view
}

/// `app` with the page open on `messages`, and what it sent for that taken.
fn opened(mut app: ClientApp, messages: Vec<AgentMessageView>, pairs: Vec<PairView>) -> ClientApp {
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.run(Command::AgentMessages);
    let view = all_on(&app);
    app.overview_view(view);
    look(&mut app, WIDE);
    app.deliver(told(true, messages, pairs, &kinds()));
    look(&mut app, WIDE);
    app.take_sent();
    app
}

fn open(messages: Vec<AgentMessageView>, pairs: Vec<PairView>) -> ClientApp {
    opened(window(0, 1, MessagesStateView::On), messages, pairs)
}

fn events(app: &mut ClientApp, size: (f32, f32), events: Vec<Event>) -> FullOutput {
    let shown = FrameIn::new(events)
        .screen(screen(size.0, size.1))
        .after(0.1);
    app.frame(shown)
}

/// A few frames without input in a window of `size`, the last one's output.
fn look(app: &mut ClientApp, size: (f32, f32)) -> FullOutput {
    for _ in 0..4 {
        events(app, size, Vec::new());
    }
    events(app, size, Vec::new())
}

fn sheet(app: &ClientApp, size: (f32, f32)) -> frame::OverlayRects {
    frame::layout(
        screen(size.0, size.1),
        app.mirror.area(),
        app.has_workspace(),
    )
}

/// The texts on the sheet that show, under its toolbar.
fn texts(app: &mut ClientApp, size: (f32, f32)) -> Vec<String> {
    let out = look(app, size);
    let r = sheet(app, size);
    let under = r.sheet.with_min_y(r.toolbar.bottom());
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) => {
                let at = s
                    .clip_rect
                    .intersect(under)
                    .intersect(t.visual_bounding_rect());
                at.is_positive().then(|| t.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}

fn has(app: &mut ClientApp, size: (f32, f32), wanted: &str) -> bool {
    texts(app, size).iter().any(|t| t == wanted)
}

/// Where `label` is on the sheet, the leftmost of several.
fn place(app: &mut ClientApp, size: (f32, f32), label: &str) -> Rect {
    let out = look(app, size);
    let on = sheet(app, size).sheet;
    let mut at: Vec<Rect> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label && on.contains(t.pos) => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .collect();
    at.sort_by(|a, b| a.left().total_cmp(&b.left()));
    *at.first()
        .unwrap_or_else(|| panic!("{label:?} is drawn on the sheet"))
}

fn click_on(app: &mut ClientApp, size: (f32, f32), label: &str) -> FullOutput {
    let at = place(app, size, label).center();
    events(app, size, vec![Event::PointerMoved(at), primary(at, true)]);
    events(app, size, vec![primary(at, false)])
}

/// How many of `shown` are the message `text`: the chosen one's is in the conversation and, perhaps cut, in its row.
fn in_both(shown: &[String], text: &str) -> usize {
    let same = |t: &&String| {
        *t == text
            || t.strip_suffix('…')
                .is_some_and(|t| t.len() > 9 && text.starts_with(t))
    };
    shown.iter().filter(same).count()
}

/// The conversations listed, from the top, by their names.
fn listed(app: &mut ClientApp, size: (f32, f32)) -> Vec<String> {
    let out = look(app, size);
    let r = sheet(app, size);
    let mut rows: Vec<(f32, String)> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t)
                if t.galley.text().contains(" ↔ ") && t.pos.x < r.sheet.left() + 60.0 =>
            {
                Some((t.pos.y, t.galley.text().to_owned()))
            }
            _ => None,
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|r| r.1).collect()
}

fn changes(app: &ClientApp) -> Vec<ClientMsg> {
    let is_change = |m: &ClientMsg| {
        matches!(
            m,
            ClientMsg::SetPairStopped { .. }
                | ClientMsg::DiscardMessage { .. }
                | ClientMsg::SetAgentMessages { .. }
                | ClientMsg::Reveal { .. }
                | ClientMsg::SwitchWorkspace { .. }
        )
    };
    app.take_sent().into_iter().filter(is_change).collect()
}

fn is_open(app: &ClientApp) -> bool {
    matches!(app.dialog.as_ref(), Some(Dialog::Messages(_)))
}

const FIRST: &str = "Encounters ↔ Level map";
const SECOND: &str = "Level map ↔ Storyteller";
const THIRD: &str = "Encounters ↔ Storyteller";

#[test]
fn messages_opens_and_the_other_tabs_leave_it() {
    let mut app = window(0, 1, MessagesStateView::On);
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.run(Command::OpenOverview);
    let view = all_on(&app);
    app.overview_view(view);
    look(&mut app, WIDE);
    let toolbar = sheet(&app, WIDE).toolbar;
    let tabs = |app: &mut ClientApp| {
        let out = look(app, WIDE);
        ["Activity", "Workspaces", "Messages", "Manage"].map(|t| button_in(&out, t, toolbar))
    };
    let before = tabs(&mut app);
    for leave in ["Activity", "Workspaces", "Manage"] {
        click_on(&mut app, WIDE, "Messages");
        assert!(is_open(&app), "before {leave}");
        assert_eq!(tabs(&mut app), before, "the tabs keep their places");
        text(&look(&mut app, WIDE), "Search messages");
        assert!(subscriptions(&app).ends_with(&[true]), "before {leave}");
        click_on(&mut app, WIDE, leave);
        assert!(!is_open(&app), "{leave}");
        assert_eq!(tabs(&mut app), before, "the tabs keep their places");
        assert_eq!(subscriptions(&app), [false], "{leave}");
        let group = app.overview.as_ref().expect("open").list_options().group;
        match leave {
            "Activity" => assert_eq!(group, GroupBy::Status),
            "Workspaces" => assert_eq!(group, GroupBy::Workspace),
            _ => assert!(matches!(
                app.dialog.as_ref(),
                Some(Dialog::WorkspaceManager(_))
            )),
        }
    }
    // From Manage, and closed with its button.
    click_on(&mut app, WIDE, "Messages");
    click_on(&mut app, WIDE, "Close");
    assert!(!app.dialog.is_open() && app.overview.is_none());
}

/// The panel's page beside a terminal still needs the feed when the sheet over it goes.
#[test]
fn leaving_the_page_keeps_the_feed_that_a_panel_shows() {
    let mut app = window(0, 1, MessagesStateView::On);
    app.open_panel(term(1));
    look(&mut app, WIDE);
    assert_eq!(subscriptions(&app), [true]);
    app.run(Command::AgentMessages);
    look(&mut app, WIDE);
    events(&mut app, WIDE, vec![press(Key::Escape)]);
    look(&mut app, WIDE);
    assert!(!is_open(&app));
    assert_eq!(subscriptions(&app), [false; 0]);
}

#[test]
fn up_and_down_choose_a_conversation_and_enter_goes_to_the_asking_terminal() {
    let mut app = open(talks(), vec![asking(2, 3, 13)]);
    assert!(has(&mut app, WIDE, "How much floor does the ambush need?"));
    for (key, shows) in [
        (Key::ArrowDown, "The vault needs a second way out."),
        (Key::ArrowDown, "Two waves, then the boss."),
        (Key::ArrowDown, "Two waves, then the boss."),
        (Key::ArrowUp, "The vault needs a second way out."),
    ] {
        events(&mut app, WIDE, vec![press(key)]);
        let shown = texts(&mut app, WIDE);
        assert_eq!(in_both(&shown, shows), 2, "{key:?}: {shown:?}");
    }
    events(&mut app, WIDE, vec![press(Key::ArrowUp)]);
    events(&mut app, WIDE, vec![press(Key::Enter)]);
    assert_eq!(changes(&app), [], "nobody asks here");
    assert!(is_open(&app));
    events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
    events(&mut app, WIDE, vec![press(Key::Enter)]);
    let reveal = ClientMsg::Reveal {
        term: term(13),
        activation_token: None,
    };
    assert_eq!(changes(&app), [reveal]);
    assert!(!app.dialog.is_open() && app.overview.is_none());
}

#[test]
fn search_matches_names_and_text() {
    let mut app = open(talks(), Vec::new());
    assert_eq!(listed(&mut app, WIDE), [FIRST, SECOND, THIRD]);
    for (query, found) in [
        ("STORY", &[SECOND, THIRD][..]),
        // In an older message than the newest.
        ("pillar", &[FIRST]),
        ("second WAY", &[SECOND]),
        ("claude", &[]),
    ] {
        events(&mut app, WIDE, vec![typed(query)]);
        assert_eq!(listed(&mut app, WIDE), found, "{query}");
        for _ in 0..query.len() {
            events(&mut app, WIDE, vec![press(Key::Backspace)]);
        }
        assert_eq!(listed(&mut app, WIDE).len(), 3, "after {query}");
    }
    events(&mut app, WIDE, vec![typed("nothing has this")]);
    assert!(has(&mut app, WIDE, "No conversation matches."));
    // The other tabs have a search of their own.
    click_on(&mut app, WIDE, "Activity");
    assert_eq!(
        app.overview.as_ref().expect("open").list_options().query,
        ""
    );
}

#[test]
fn the_newest_conversation_is_first_and_the_choice_stays_put() {
    let mut app = open(talks(), Vec::new());
    events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
    assert!(has(&mut app, WIDE, SECOND));
    let new = message(6, encounters(), storyteller(), "Three waves.");
    app.deliver(told(false, vec![new], Vec::new(), &kinds()));
    assert_eq!(listed(&mut app, WIDE), [THIRD, FIRST, SECOND]);
    let shown = texts(&mut app, WIDE);
    let vault = "The vault needs a second way out.";
    assert_eq!(in_both(&shown, vault), 2, "still the chosen one");

    // It goes: the newest takes its place.
    app.deliver(ServerMsg::AgentMessages {
        reset: false,
        messages: WireVec::default(),
        dropped: [2].into(),
        pairs: WireVec::default(),
        kinds: WireVec::cut(kinds()),
    });
    assert_eq!(listed(&mut app, WIDE), [THIRD, FIRST]);
    let shown = texts(&mut app, WIDE);
    assert_eq!(
        shown.iter().filter(|t| *t == "Three waves.").count(),
        2,
        "{shown:?}"
    );
}

/// `n` conversations of `Encounters`, the newest with `Agent 1`.
fn many(n: u64) -> Vec<AgentMessageView> {
    (1..=n)
        .map(|i| {
            message(
                n + 1 - i,
                encounters(),
                party(100 + i, &format!("Agent {i}"), None),
                "Hello",
            )
        })
        .collect()
}

/// The server sends everything in parts, the newest message first. What a frame between two of them chose stays the
/// newest, and what the user chose there stays chosen.
#[test]
fn a_frame_between_two_parts_chooses_the_newest_conversation() {
    for (downs, chosen) in [(0, "Encounters ↔ Agent 1"), (2, "Encounters ↔ Agent 3")] {
        let mut all = many(40);
        let older = all.split_off(32);
        let mut app = open(all, Vec::new());
        assert_eq!(heading(&mut app), "Encounters ↔ Agent 1");
        for _ in 0..downs {
            events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
        }
        assert_eq!(heading(&mut app), chosen);
        app.deliver(told(false, older, Vec::new(), &kinds()));
        assert_eq!(heading(&mut app), chosen, "after the second part");
        let first = listed(&mut app, WIDE).swap_remove(0);
        assert_eq!(first, "Encounters ↔ Agent 1");
    }
}

/// The names over the conversation beside the list.
fn heading(app: &mut ClientApp) -> String {
    let out = look(app, WIDE);
    let beside_the_list = sheet(app, WIDE).sheet.left() + 300.0;
    let names = shapes(&out).into_iter().find_map(|s| match s {
        Shape::Text(t) if t.pos.x > beside_the_list && t.galley.text().contains(" ↔ ") => {
            Some(t.galley.text().to_owned())
        }
        _ => None,
    });
    names.expect("a conversation is shown")
}

#[test]
fn the_chosen_row_stays_in_view_when_the_order_changes() {
    let mut app = open(many(30), Vec::new());
    for _ in 0..3 {
        events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
    }
    let row = "Encounters ↔ Agent 4";
    assert!(listed(&mut app, WIDE).iter().any(|r| r == row));
    // Every other one gets a newer message, so the chosen one is last.
    let newer = (1..=30_u64)
        .filter(|i| *i != 4)
        .map(|i| {
            message(
                100 + i,
                encounters(),
                party(100 + i, &format!("Agent {i}"), None),
                "Hi",
            )
        })
        .collect();
    app.deliver(told(false, newer, Vec::new(), &kinds()));
    let rows = listed(&mut app, WIDE);
    assert_eq!(rows.last().map(String::as_str), Some(row), "{rows:?}");
}

#[test]
fn turning_a_kind_on_sends_set_agent_messages() {
    let mut app = open(talks(), Vec::new());
    for (label, adapter, on) in [
        ("Codex: Off", "codex", true),
        ("Claude Code: On", "claude-code", false),
    ] {
        click_on(&mut app, WIDE, label);
        let adapter = WireText::cut(adapter);
        assert_eq!(changes(&app), [ClientMsg::SetAgentMessages { adapter, on }]);
        assert!(has(&mut app, WIDE, label), "it says what the server says");
    }
    let now = [
        kind("claude-code", "Claude Code", false),
        kind("codex", "Codex", true),
    ];
    app.deliver(told(false, Vec::new(), Vec::new(), &now));
    assert!(has(&mut app, WIDE, "Codex: On") && has(&mut app, WIDE, "Claude Code: Off"));
}

/// It takes seconds. A second click meanwhile would be another wish.
#[test]
fn a_kind_that_is_being_changed_says_so_and_takes_no_click() {
    let mut app = open(talks(), Vec::new());
    for (change, label) in [
        (KindChangeView::TurningOn, "Codex: Turning on…"),
        (KindChangeView::TurningOff, "Codex: Turning off…"),
    ] {
        let mut codex = kind("codex", "Codex", false);
        codex.change = Some(change);
        app.deliver(told(false, Vec::new(), Vec::new(), &[codex]));
        for size in [WIDE, NARROW] {
            click_on(&mut app, size, label);
            assert_eq!(changes(&app), [], "{label}");
            assert!(has(&mut app, size, label));
        }
    }
    let codex = kind("codex", "Codex", true);
    app.deliver(told(false, Vec::new(), Vec::new(), &[codex]));
    click_on(&mut app, WIDE, "Codex: On");
    assert_eq!(changes(&app).len(), 1);
}

#[test]
fn an_empty_page_says_how_to_start() {
    let mut app = window(0, 1, MessagesStateView::On);
    app.run(Command::AgentMessages);
    assert!(has(&mut app, WIDE, "Loading…"));
    app.deliver(told(true, Vec::new(), Vec::new(), &kinds()));
    let start = "No messages yet. Ask an agent to message another by its tab name.";
    for size in [WIDE, NARROW] {
        assert!(has(&mut app, size, start), "{size:?}");
    }
    let off = [
        kind("claude-code", "Claude Code", false),
        kind("codex", "Codex", false),
    ];
    app.deliver(told(false, Vec::new(), Vec::new(), &off));
    let shown = texts(&mut app, WIDE);
    assert!(!shown.iter().any(|t| t == start), "{shown:?}");
    let off = "Messages between agents are off. Turn them on below for each kind of agent.";
    assert!(shown.iter().any(|t| t == off), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Claude Code: Off"));
}

#[test]
fn it_works_in_a_window_with_no_workspace() {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    app.settle();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(witty_protocol::OverviewRequest::Show);
    let mut app = opened(app, talks(), vec![asking(1, 2, 1)]);
    let mut view = all_on(&app);
    view.workspaces
        .iter_mut()
        .for_each(|w| w.window = Some(WindowId::from(7)));
    app.overview_view(view);
    assert_eq!(listed(&mut app, WIDE), [FIRST, SECOND, THIRD]);
    let closes = |out: &FullOutput| {
        out.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close)
    };
    // The window that shows the terminal comes to the front, and this one has nothing more to show.
    let mut out = click_on(&mut app, WIDE, "Go to Encounters");
    let reveals = |m: &ClientMsg| matches!(m, ClientMsg::Reveal { term: t, .. } if *t == term(1));
    // It waits a moment for the token that lets it raise the other window.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !changes(&app).iter().any(reveals) {
        assert!(!closes(&out), "not before it asked for the terminal");
        assert!(std::time::Instant::now() < until, "never asked");
        std::thread::sleep(std::time::Duration::from_millis(20));
        out = events(&mut app, WIDE, Vec::new());
    }
    assert!(closes(&out));

    let mut app = ClientApp::for_test();
    app.settle();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(witty_protocol::OverviewRequest::Show);
    let mut app = opened(app, talks(), Vec::new());
    let out = events(&mut app, WIDE, vec![press(Key::Escape)]);
    assert!(closes(&out), "as the Overview does there");
}

/// A row says who is asked about and who is stopped before how far the newest message came.
#[test]
fn a_row_shows_its_newest_message_and_its_state() {
    let mut messages = talks();
    messages[4].text = WireText::cut("Which doors\nclose when the fight starts?");
    messages[4].state = DeliveryView::NotSent;
    let mut app = open(messages, vec![asking(1, 2, 1), stopped(1, 3)]);
    let rows = sheet(&app, WIDE)
        .list
        .with_max_x(sheet(&app, WIDE).list.left() + 290.0);
    let shown = drawn_in(&look(&mut app, WIDE), rows);
    for part in [
        "Asking you",
        "Waiting",
        "Stopped",
        "Two waves, then the boss.",
    ] {
        assert!(shown.iter().any(|t| t == part), "{part}: {shown:?}");
    }
    assert!(
        shown.iter().any(|t| t.starts_with("Which doors close")),
        "on one line: {shown:?}"
    );
}

#[test]
fn an_open_question_says_how_many_messages_and_leads_to_its_terminal() {
    let mut app = open(talks(), vec![asking(1, 2, 1)]);
    assert!(has(
        &mut app,
        WIDE,
        "6 messages without you. Encounters is asking whether to continue."
    ));
    let with = |count| PairView {
        without_user: count,
        ..asking(1, 2, 12)
    };
    for (count, says) in [
        (
            Some(1),
            "1 message without you. Level map is asking whether to continue.",
        ),
        (
            None,
            "Witty may have lost your last answer. Level map is asking whether to continue.",
        ),
    ] {
        app.deliver(told(false, Vec::new(), vec![with(count)], &kinds()));
        assert!(has(&mut app, WIDE, says), "{says}");
    }
    click_on(&mut app, WIDE, "Go to Level map");
    let reveals = |m: &ClientMsg| matches!(m, ClientMsg::Reveal { term: t, .. } if *t == term(12));
    assert!(changes(&app).iter().any(reveals));
    assert!(!app.dialog.is_open() && app.overview.is_none());
}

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
        message(1, encounters(), encounters(), "A note to myself"),
        message(2, witty, encounters(), "Your message was not delivered"),
    ];
    let mut app = open(messages, Vec::new());
    assert_eq!(listed(&mut app, WIDE), ["Encounters ↔ Encounters"]);
    let shown = texts(&mut app, WIDE);
    assert!(shown.iter().any(|t| t == "A note to myself"));
    assert!(!shown.iter().any(|t| t.starts_with("Stop")), "{shown:?}");
}

/// Names repeat: agents choose their own.
#[test]
fn conversations_that_read_the_same_are_told_apart() {
    let named = |id, name: &str, agent: &str, t: u64| PartyView {
        agent: WireName::cut(agent),
        ..party(id, name, Some(t))
    };
    let map = |id, agent, t| named(id, "Level map", agent, t);
    let mut app = open(
        vec![
            message(1, encounters(), map(5, "Codex", 21), "one"),
            message(2, encounters(), map(6, "Claude Code", 22), "two"),
        ],
        Vec::new(),
    );
    let shown = texts(&mut app, WIDE);
    for part in [
        "Claude Code ↔ Codex · one",
        "Claude Code ↔ Claude Code · two",
    ] {
        assert!(shown.iter().any(|t| t == part), "{part}: {shown:?}");
    }
    // The same program too: their tabs.
    let mut app = open(
        vec![
            message(1, encounters(), map(5, "Claude Code", 12), "one"),
            message(2, encounters(), map(6, "Claude Code", 13), "two"),
        ],
        Vec::new(),
    );
    let shown = texts(&mut app, WIDE);
    let tabs = |t: &String| t.starts_with("game, tab 1 ↔ game, tab ");
    let rows: Vec<&String> = shown.iter().filter(|t| tabs(t)).collect();
    assert!(
        rows.iter()
            .any(|t| t.starts_with("game, tab 1 ↔ game, tab 2")),
        "{shown:?}"
    );
    assert!(
        rows.iter()
            .any(|t| t.starts_with("game, tab 1 ↔ game, tab 3")),
        "{shown:?}"
    );
}

/// The same two names and programs the other way round read the same, so the tabs tell them apart.
#[test]
fn conversations_named_the_other_way_round_are_told_apart() {
    let agent = |id, name: &str, agent: &str, t: u64| PartyView {
        agent: WireName::cut(agent),
        ..party(id, name, Some(t))
    };
    let alpha = |id, t| agent(id, "Alpha", "Claude Code", t);
    let beta = |id, t| agent(id, "Beta", "Codex", t);
    let mut app = open(
        vec![
            message(1, alpha(1, 1), beta(2, 12), "one"),
            message(2, beta(3, 12), alpha(4, 13), "two"),
        ],
        Vec::new(),
    );
    let shown = texts(&mut app, WIDE);
    for part in ["game, tab 1 ↔ game, tab 2", "game, tab 2 ↔ game, tab 3"] {
        assert!(
            shown.iter().any(|t| t.starts_with(part)),
            "{part}: {shown:?}"
        );
    }
}

/// The view `all_on` gives, with the terminal of `Level map` as the scratch terminal, whose agent takes part as `state`.
fn with_scratch(app: &ClientApp, state: MessagesStateView) -> OverviewView {
    let agents = [
        (1, "Encounters", MessagesStateView::On),
        (12, "Level map", state),
    ];
    let mut ws = workspace(app, "game", &agents);
    let mut tabs = std::mem::take(&mut ws.tabs).into_vec();
    let mut scratch = tabs.pop().expect("its tab");
    ws.scratch_terminal = std::mem::take(&mut scratch.terminals).into_vec().pop();
    ws.tabs = WireVec::cut(tabs);
    let mut view = OverviewView::default();
    view.workspaces = [ws].into();
    view
}

#[test]
fn an_agent_in_the_scratch_terminal_is_listed_when_it_cannot_take_part() {
    let mut app = open(Vec::new(), Vec::new());
    let restart = MessagesStateView::NeedsRestart {
        command: WireText::cut("claude --resume abc"),
        other_tab: false,
    };
    let view = with_scratch(&app, restart);
    app.overview_view(view);
    assert!(has(&mut app, WIDE, "Level map"));
    click_on(&mut app, WIDE, "Show how");
    assert!(has(&mut app, WIDE, "claude --resume abc"));
}

#[test]
fn a_conversation_with_the_scratch_terminal_says_so() {
    let map = |id, t| party(id, "Level map", Some(t));
    let messages = vec![
        message(1, encounters(), map(5, 12), "one"),
        message(2, encounters(), map(6, 1), "two"),
    ];
    let mut app = open(messages, Vec::new());
    let view = with_scratch(&app, MessagesStateView::On);
    app.overview_view(view);
    let shown = texts(&mut app, WIDE);
    let part = "game, tab 1 ↔ game, scratch";
    assert!(shown.iter().any(|t| t.starts_with(part)), "{shown:?}");
}

#[test]
fn one_column_shows_the_list_or_the_conversation() {
    let mut app = open(talks(), vec![asking(1, 2, 1)]);
    let pillar = "40 tiles, and no pillar near a door.";
    assert!(!sheet(&app, NARROW).shows_preview());
    assert_eq!(listed(&mut app, NARROW).len(), 3);
    assert!(!has(&mut app, NARROW, pillar));
    click_on(&mut app, NARROW, FIRST);
    assert!(has(&mut app, NARROW, pillar));
    assert!(!has(&mut app, NARROW, THIRD));
    click_on(&mut app, NARROW, "All conversations");
    assert_eq!(listed(&mut app, NARROW).len(), 3);
    // With the keys: Enter opens it, and then goes to who asks.
    events(&mut app, NARROW, vec![press(Key::Enter)]);
    assert!(has(&mut app, NARROW, pillar));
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
    let vault = "The vault needs a second way out.";
    assert!(has(&mut app, NARROW, vault));
    assert_eq!(listed(&mut app, WIDE), [FIRST, SECOND, THIRD]);
    assert!(has(&mut app, WIDE, vault));
    assert!(has(&mut app, NARROW, vault));
}

/// Nothing leaves the sheet or covers the toolbar, however small the window.
#[test]
fn everything_stays_inside_a_small_sheet() {
    for height in [160.0, 220.0, 300.0, 420.0] {
        for width in [240.0, 326.0, 480.0, 700.0, 1000.0] {
            let mut app = open(talks(), vec![asking(1, 2, 1)]);
            for open in [false, true] {
                let size = (width, height);
                if open {
                    events(&mut app, size, vec![press(Key::Enter)]);
                }
                if !is_open(&app) {
                    continue;
                }
                let out = look(&mut app, size);
                let r = sheet(&app, size);
                // What the page draws comes after the dimmed window.
                let scrim = |s: &egui::epaint::ClippedShape| matches!(&s.shape, Shape::Rect(r) if r.fill == app.chrome.scrim);
                let first = out.shapes.iter().rposition(scrim).expect("the scrim");
                for s in &out.shapes[first..] {
                    let Shape::Text(t) = &s.shape else { continue };
                    let at = t.visual_bounding_rect().intersect(s.clip_rect);
                    if !at.is_positive() {
                        continue;
                    }
                    assert!(
                        r.sheet.expand(0.5).contains_rect(at),
                        "{size:?} {open}: {:?}",
                        t.galley.text()
                    );
                }
            }
        }
    }
}

fn restarts(app: &ClientApp, other_tab: bool) -> OverviewView {
    let restart = MessagesStateView::NeedsRestart {
        command: WireText::cut("claude --resume abc"),
        other_tab,
    };
    let not_yet = MessagesStateView::NotYet {
        why: WireText::cut(NO_SESSION),
    };
    let agents = [
        (1, "Encounters", MessagesStateView::On),
        (14, "✳ Characters", restart),
        (15, "Loot", not_yet),
        (16, "Music", MessagesStateView::TurnedOff),
    ];
    let mut view = OverviewView::default();
    // In a workspace of another window: every agent counts.
    view.workspaces = [workspace(app, "art", &agents)].into();
    view
}

#[test]
fn an_agent_that_cannot_take_part_is_listed_with_what_to_do() {
    for (other_tab, says) in [
        (true, "Close this agent, then run this in another tab:"),
        (false, "Exit this agent, then run this in the same tab:"),
    ] {
        let mut app = open(talks(), Vec::new());
        let view = restarts(&app, other_tab);
        app.overview_view(view);
        let shown = texts(&mut app, WIDE);
        for part in [
            "Characters",
            "Can't receive messages until it restarts.",
            "Loot",
        ] {
            assert!(shown.iter().any(|t| t == part), "{part}: {shown:?}");
        }
        assert!(shown.iter().any(|t| t == NO_SESSION), "{shown:?}");
        assert!(
            !shown.iter().any(|t| t == "Music" || t == says),
            "{shown:?}"
        );
        click_on(&mut app, WIDE, "Show how");
        assert!(has(&mut app, WIDE, says) && has(&mut app, WIDE, "claude --resume abc"));
        let out = click_on(&mut app, WIDE, "Copy command");
        let mut got = copied(&out);
        got.extend(copied(&events(&mut app, WIDE, Vec::new())));
        assert_eq!(got, ["claude --resume abc"]);
        click_on(&mut app, WIDE, "Hide");
        assert!(!has(&mut app, WIDE, says));
    }
}

/// Every line of the reason shows, and nothing covers it, whether the list is narrow or low.
#[test]
fn the_reason_an_agent_cannot_take_part_is_never_cut() {
    let why = NO_SESSION;
    for size in [WIDE, LEAST_WIDE, NARROW, (240.0, 700.0), (900.0, 330.0)] {
        for messages in [talks(), Vec::new()] {
            let mut app = open(messages, Vec::new());
            let view = restarts(&app, true);
            app.overview_view(view);
            look(&mut app, size);
            // A low list scrolls: to its end.
            let at = sheet(&app, size).list.left_center() + vec2(20.0, 0.0);
            let wheel = Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -2000.0),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
            };
            events(&mut app, size, vec![Event::PointerMoved(at), wheel]);
            for _ in 0..10 {
                look(&mut app, size);
            }
            let out = look(&mut app, size);
            let drawn = |text: &str| {
                let found = out.shapes.iter().find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == text => {
                        Some((t.galley.rect.translate(t.pos.to_vec2()), s.clip_rect, t))
                    }
                    _ => None,
                });
                found.unwrap_or_else(|| panic!("{size:?}: {text:?} is drawn"))
            };
            let (reason, clip, galley) = drawn(why);
            assert!(!galley.galley.elided, "{size:?}");
            assert!(
                clip.expand(0.5).contains_rect(reason),
                "{size:?}: {reason:?} in {clip:?}"
            );
            let (name, ..) = drawn("Loot");
            assert!(
                name.bottom() <= reason.top() + 1.0,
                "{size:?}: {name:?} {reason:?}"
            );
            // The agent above has a reason that wraps too in the narrowest sheet.
            if size.1 > 400.0 {
                let (above, ..) = drawn("Can't receive messages until it restarts.");
                assert!(above.bottom() < name.top(), "{size:?}: {above:?} {name:?}");
            }
        }
    }
}

/// Where the other tabs have their Show under the search, this page has none, and starts there.
#[test]
fn the_page_starts_right_under_its_toolbar() {
    for (width, two_rows) in [
        (240.0, false),
        (380.0, false),
        (600.0, true),
        (1200.0, true),
    ] {
        let size = (width, 700.0);
        let mut app = open(talks(), Vec::new());
        look(&mut app, size);
        let toolbar = sheet(&app, size).toolbar;
        let parts = crate::overview::toolbar_layout::parts(toolbar);
        let out = look(&mut app, size);
        let row = shapes(&out).into_iter().find_map(|s| match s {
            Shape::Rect(r) if r.fill == app.chrome.selection && r.rect.height() > 40.0 => {
                Some(r.rect)
            }
            _ => None,
        });
        let row = row.expect("the chosen row");
        let gap = row.top() - parts.search.bottom();
        assert!((gap - 12.0).abs() < 0.6, "{width}: {gap} under the search");
        assert_eq!(toolbar.bottom() - parts.search.bottom() < 1.0, two_rows);
    }
}

/// Only the page's own content moves for it: the tabs, the search box and Close are where the other pages have them.
#[test]
fn a_narrow_toolbar_does_not_move_with_the_tab() {
    let mut app = open(talks(), Vec::new());
    let places = |app: &mut ClientApp| {
        ["Activity", "Workspaces", "Messages", "Manage", "Close"].map(|t| place(app, NARROW, t))
    };
    let here = places(&mut app);
    for tab in ["Manage", "Messages", "Workspaces", "Activity"] {
        click_on(&mut app, NARROW, tab);
        assert_eq!(places(&mut app), here, "{tab}");
    }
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
        select_word(&mut app, "How much floor does the ambush need?");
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
    select_word(&mut app, "How much floor does the ambush need?");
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
    select_word(&mut app, "How much floor does the ambush need?");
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

/// The tabs keep the keyboard over all four, both ways.
#[test]
fn the_arrows_go_on_from_page_to_page() {
    let mut app = window(0, 1, MessagesStateView::On);
    app.run(Command::OpenOverview);
    look(&mut app, WIDE);
    click_on(&mut app, WIDE, "Activity");
    let at = |app: &ClientApp| match app.dialog.as_ref() {
        Some(Dialog::Messages(_)) => "Messages",
        Some(Dialog::WorkspaceManager(_)) => "Manage",
        _ => match app.overview.as_ref().expect("open").list_options().group {
            GroupBy::Status => "Activity",
            GroupBy::Workspace => "Workspaces",
        },
    };
    let mut seen = vec![at(&app)];
    for key in [Key::ArrowRight, Key::ArrowLeft] {
        for _ in 0..3 {
            events(&mut app, WIDE, vec![press(key)]);
            look(&mut app, WIDE);
            seen.push(at(&app));
        }
    }
    let there = ["Activity", "Workspaces", "Messages", "Manage"];
    let back = ["Messages", "Workspaces", "Activity"];
    assert_eq!(seen, [&there[..], &back[..]].concat());
}

/// A page opened with a click or its shortcut takes what is typed into its search, also from tabs that had the keyboard.
#[test]
fn a_clicked_page_takes_what_is_typed() {
    let manage_keys = Event::Key {
        key: Key::E,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::SHIFT,
    };
    for from in ["Workspaces", "the arrows"] {
        for to in ["Messages", "Manage", "the shortcut"] {
            let mut app = window(0, 1, MessagesStateView::On);
            crate::chrome::apply_style(&app.ctx, &app.chrome);
            app.run(Command::OpenOverview);
            look(&mut app, WIDE);
            click_on(&mut app, WIDE, "Workspaces");
            if from == "the arrows" {
                // On the page beside the wanted one, with the keyboard on its tab.
                for _ in 0..if to == "Messages" { 2 } else { 1 } {
                    events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
                    look(&mut app, WIDE);
                }
            }
            if to == "the shortcut" {
                events(&mut app, WIDE, vec![manage_keys.clone()]);
            } else {
                click_on(&mut app, WIDE, to);
            }
            look(&mut app, WIDE);
            events(&mut app, WIDE, vec![typed("dragon")]);
            look(&mut app, WIDE);
            let out = look(&mut app, WIDE);
            let written = shapes(&out)
                .into_iter()
                .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == "dragon"));
            assert!(written, "from {from} to {to}");
        }
    }
}

/// Text typed while the tabs have the keyboard starts a search, on both pages that have one of their own, and the
/// keyboard goes there. A space presses the tab, as Enter does.
#[test]
fn typing_on_the_tabs_starts_a_search() {
    for (to, steps) in [("Messages", 1), ("Manage", 2)] {
        let mut app = window(0, 1, MessagesStateView::On);
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.run(Command::OpenOverview);
        look(&mut app, WIDE);
        click_on(&mut app, WIDE, "Workspaces");
        for _ in 0..steps {
            events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
            look(&mut app, WIDE);
        }
        let shows = |app: &mut ClientApp, text: &str| {
            let out = look(app, WIDE);
            shapes(&out)
                .into_iter()
                .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == text))
        };
        let hint = if to == "Messages" {
            "Search messages"
        } else {
            "Filter by name or path"
        };
        for keys in [vec![press(Key::Space), typed(" ")], vec![press(Key::Enter)]] {
            events(&mut app, WIDE, keys);
            assert!(shows(&mut app, hint), "{to}: the search is empty");
        }
        for part in ["d", "ra", "gon"] {
            events(&mut app, WIDE, vec![typed(part)]);
        }
        assert!(shows(&mut app, "dragon"), "{to}");
        // The keyboard has left the tabs.
        events(&mut app, WIDE, vec![press(Key::ArrowLeft)]);
        assert!(shows(&mut app, "dragon"), "{to}: still open");
        events(&mut app, WIDE, vec![typed("i")]);
        assert!(shows(&mut app, "dragoin"), "{to}: the caret moved");
    }
}

/// An input method works on the tabs as in the search box: the first word that it commits is searched for.
#[test]
fn an_input_method_on_the_tabs_starts_a_search() {
    for steps in [1, 2] {
        let mut app = window(0, 1, MessagesStateView::On);
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.run(Command::OpenOverview);
        look(&mut app, WIDE);
        click_on(&mut app, WIDE, "Workspaces");
        for _ in 0..steps {
            events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
            look(&mut app, WIDE);
        }
        let out = look(&mut app, WIDE);
        let ime = out.platform_output.ime.expect("the platform's is on");
        let search = crate::overview::toolbar_layout::parts(sheet(&app, WIDE).toolbar).search;
        assert!(search.contains_rect(ime.cursor_rect), "{ime:?}");
        // The keyboard stays on the tabs while a word is composed: moving it would end that.
        let keyboard = |app: &ClientApp| app.ctx.memory(egui::Memory::focused);
        let on_tabs = keyboard(&app);
        for end in [vec![preedit("rsyuu")], vec![preedit(""), commit("")]] {
            events(&mut app, WIDE, end);
            assert_eq!(keyboard(&app), on_tabs, "{steps}");
        }
        let mut shows = |events_: Vec<Event>, text: &str| {
            events(&mut app, WIDE, events_);
            shapes(&look(&mut app, WIDE))
                .into_iter()
                .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == text))
        };
        assert!(shows(vec![preedit(""), commit("竜")], "竜"), "{steps}");
        assert!(shows(vec![typed("a")], "竜a"), "{steps}: typed on");
    }
}

/// The user turned input methods off, which holds here as in the search box.
#[test]
fn no_input_method_works_on_the_tabs_once_it_is_turned_off() {
    for steps in [1, 2] {
        let mut app = window(0, 1, MessagesStateView::On);
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.settings.get_mut().keyboard.ime = false;
        app.run(Command::OpenOverview);
        look(&mut app, WIDE);
        click_on(&mut app, WIDE, "Workspaces");
        for _ in 0..steps {
            events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
            look(&mut app, WIDE);
        }
        assert!(
            look(&mut app, WIDE).platform_output.ime.is_none(),
            "{steps}"
        );
        events(&mut app, WIDE, vec![preedit(""), commit("竜")]);
        let draws = |app: &mut ClientApp, text: &str| {
            let is = |s: &Shape| matches!(s, Shape::Text(t) if t.galley.text() == text);
            shapes(&look(app, WIDE)).into_iter().any(is)
        };
        assert!(!draws(&mut app, "竜"), "{steps}");
        events(&mut app, WIDE, vec![typed("dragon")]);
        assert!(
            draws(&mut app, "dragon"),
            "{steps}: the keyboard still searches"
        );
    }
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

#[test]
fn a_long_list_lays_out_only_the_rows_in_view() {
    let mut app = open(many(300), Vec::new());
    let rows = listed(&mut app, WIDE);
    assert!((5..30).contains(&rows.len()), "{} rows", rows.len());
    assert_eq!(
        rows.first().map(String::as_str),
        Some("Encounters ↔ Agent 1")
    );
}

/// A settled frame costs the same for each row, in view or not.
#[test]
fn an_unchanged_frame_allocates_nothing_for_a_row() {
    isolated(|| {
        let cost = |n: u64| {
            let mut app = open(many(n), Vec::new());
            for _ in 0..10 {
                look(&mut app, WIDE);
            }
            let [cost] = settled_costs(|| [allocations(|| events(&mut app, WIDE, Vec::new())).1]);
            cost
        };
        let few = [1, 2, 3, 4].map(cost);
        assert_eq!(few, [few[0]; 4]);
        // More than fit, which costs a scroll bar once.
        let many = [40, 80].map(cost);
        assert_eq!(many[0], many[1]);
    });
}

/// Two columns with little room for the conversation.
const LEAST_WIDE: (f32, f32) = (720.0, 700.0);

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
    assert!(whole.contains(&"Encounters"), "a sender: {whole:?}");
}

/// The scroll bar under the switches leaves them their whole height.
#[test]
fn a_switch_is_not_cut_by_the_scroll_bar_under_it() {
    let mut app = open(talks(), Vec::new());
    let size = (240.0, 700.0);
    let label = place(&mut app, size, "Claude Code: On");
    let out = look(&mut app, size);
    let mut buttons = 0;
    for s in &out.shapes {
        let Shape::Rect(b) = &s.shape else { continue };
        if b.fill != app.chrome.accent || !b.rect.contains(label.center()) {
            continue;
        }
        let at = b.visual_bounding_rect();
        let clip = s.clip_rect.y_range();
        assert!(clip.contains(at.top()), "{at:?} in {clip:?}");
        assert!(clip.contains(at.bottom()), "{at:?} in {clip:?}");
        buttons += 1;
    }
    assert_eq!(buttons, 1, "the switch is drawn");
}

/// Messages scrolled out of the conversation fade into its card, not into the sheet around it.
#[test]
fn messages_fade_into_the_card() {
    let text = "Forty tiles of clear floor.";
    let long = (1..=60).map(|i| message(i, encounters(), level_map(), text));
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
