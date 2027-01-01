//! The list of conversations: their order and the choice, the search, what a row says, and the agents that cannot take
//! part under it.

use super::*;

/// What the server says about a Codex terminal that shows no session: the longest reason a row has.
const NO_SESSION: &str = "Witty can't tell which session this is. It may be new, or its name is long or not unique. \
                          Messages wait until it can; /rename to a short, unique name helps.";

/// How many of `shown` are the message `text`: the chosen one's is in the conversation and, perhaps cut, in its row.
fn in_both(shown: &[String], text: &str) -> usize {
    let same = |t: &&String| {
        *t == text
            || t.strip_suffix('…')
                .is_some_and(|t| t.len() > 9 && text.starts_with(t))
    };
    shown.iter().filter(same).count()
}

#[test]
fn up_and_down_choose_a_conversation_and_enter_goes_to_the_asking_terminal() {
    let mut app = open(talks(), vec![asking(2, 3, 13)]);
    assert!(has(&mut app, WIDE, "How much space does the banner need?"));
    for (key, shows) in [
        (Key::ArrowDown, "The popup needs a shorter title."),
        (Key::ArrowDown, "Two lines, then the logo."),
        (Key::ArrowDown, "Two lines, then the logo."),
        (Key::ArrowUp, "The popup needs a shorter title."),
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
        ("TRANS", &[SECOND, THIRD][..]),
        // In an older message than the newest.
        ("button", &[FIRST]),
        ("shorter TITLE", &[SECOND]),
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
    let new = message(6, dashboards(), translation(), "Three lines.");
    app.deliver(told(false, vec![new], Vec::new(), &kinds()));
    assert_eq!(listed(&mut app, WIDE), [THIRD, FIRST, SECOND]);
    let shown = texts(&mut app, WIDE);
    let popup = "The popup needs a shorter title.";
    assert_eq!(in_both(&shown, popup), 2, "still the chosen one");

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
        shown.iter().filter(|t| *t == "Three lines.").count(),
        2,
        "{shown:?}"
    );
}

/// `n` conversations of `Dashboards`, the newest with `Agent 1`.
fn many(n: u64) -> Vec<AgentMessageView> {
    (1..=n)
        .map(|i| {
            message(
                n + 1 - i,
                dashboards(),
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
    for (downs, chosen) in [(0, "Dashboards ↔ Agent 1"), (2, "Dashboards ↔ Agent 3")] {
        let mut all = many(40);
        let older = all.split_off(32);
        let mut app = open(all, Vec::new());
        assert_eq!(heading(&mut app), "Dashboards ↔ Agent 1");
        for _ in 0..downs {
            events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
        }
        assert_eq!(heading(&mut app), chosen);
        app.deliver(told(false, older, Vec::new(), &kinds()));
        assert_eq!(heading(&mut app), chosen, "after the second part");
        let first = listed(&mut app, WIDE).swap_remove(0);
        assert_eq!(first, "Dashboards ↔ Agent 1");
    }
}

#[test]
fn the_chosen_row_stays_in_view_when_the_order_changes() {
    let mut app = open(many(30), Vec::new());
    for _ in 0..3 {
        events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
    }
    let row = "Dashboards ↔ Agent 4";
    assert!(listed(&mut app, WIDE).iter().any(|r| r == row));
    // Every other one gets a newer message, so the chosen one is last.
    let newer = (1..=30_u64)
        .filter(|i| *i != 4)
        .map(|i| {
            message(
                100 + i,
                dashboards(),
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

/// A row says who is asked about and who is stopped before how far the newest message came.
#[test]
fn a_row_shows_its_newest_message_and_its_state() {
    let mut messages = talks();
    messages[4].text = WireText::cut("Which links\nclose when the offer starts?");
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
        "Two lines, then the logo.",
    ] {
        assert!(shown.iter().any(|t| t == part), "{part}: {shown:?}");
    }
    assert!(
        shown.iter().any(|t| t.starts_with("Which links close")),
        "on one line: {shown:?}"
    );
}

/// Names repeat: agents choose their own.
#[test]
fn conversations_that_read_the_same_are_told_apart() {
    let named = |id, name: &str, agent: &str, t: u64| PartyView {
        agent: WireName::cut(agent),
        ..party(id, name, Some(t))
    };
    let map = |id, agent, t| named(id, "Price API", agent, t);
    let mut app = open(
        vec![
            message(1, dashboards(), map(5, "Codex", 21), "one"),
            message(2, dashboards(), map(6, "Claude Code", 22), "two"),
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
            message(1, dashboards(), map(5, "Claude Code", 12), "one"),
            message(2, dashboards(), map(6, "Claude Code", 13), "two"),
        ],
        Vec::new(),
    );
    let shown = texts(&mut app, WIDE);
    let tabs = |t: &String| t.starts_with("shop, tab 1 ↔ shop, tab ");
    let rows: Vec<&String> = shown.iter().filter(|t| tabs(t)).collect();
    assert!(
        rows.iter()
            .any(|t| t.starts_with("shop, tab 1 ↔ shop, tab 2")),
        "{shown:?}"
    );
    assert!(
        rows.iter()
            .any(|t| t.starts_with("shop, tab 1 ↔ shop, tab 3")),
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
    for part in ["shop, tab 1 ↔ shop, tab 2", "shop, tab 2 ↔ shop, tab 3"] {
        assert!(
            shown.iter().any(|t| t.starts_with(part)),
            "{part}: {shown:?}"
        );
    }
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
    assert!(has(&mut app, WIDE, "Price API"));
    click_on(&mut app, WIDE, "Show how");
    assert!(has(&mut app, WIDE, "claude --resume abc"));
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
        (1, "Dashboards", MessagesStateView::On),
        (14, "✳ Appearance", restart),
        (15, "Tags", not_yet),
        (16, "Theme", MessagesStateView::TurnedOff),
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
            "Appearance",
            "Can't receive messages until it restarts.",
            "Tags",
        ] {
            assert!(shown.iter().any(|t| t == part), "{part}: {shown:?}");
        }
        assert!(shown.iter().any(|t| t == NO_SESSION), "{shown:?}");
        assert!(
            !shown.iter().any(|t| t == "Theme" || t == says),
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
            let (name, ..) = drawn("Tags");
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

#[test]
fn a_long_list_lays_out_only_the_rows_in_view() {
    let mut app = open(many(300), Vec::new());
    let rows = listed(&mut app, WIDE);
    assert!((5..30).contains(&rows.len()), "{} rows", rows.len());
    assert_eq!(
        rows.first().map(String::as_str),
        Some("Dashboards ↔ Agent 1")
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
