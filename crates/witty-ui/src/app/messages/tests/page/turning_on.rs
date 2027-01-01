//! Turning messages on and off with the switches in the page's footer, and the question that one calls up: it takes the
//! page's place and gives way to it again.

use witty_protocol::{ConsentAbout, ConsentChoice, ConsentKindView, ConsentView};

use super::*;

const COMMAND: &str = "codex mcp add witty -- /usr/bin/witty-server mcp codex";
const HEADING: &str = "Let Codex message your other agents?";

/// The question about messages for the kind `adapter`, called `name`.
fn asks_for(adapter: &str, name: &str, question: u64) -> ServerMsg {
    let mut v = ConsentView::default();
    v.adapter = WireText::cut(adapter);
    v.agent_name = WireName::cut(name);
    v.summary = WireText::cut("Codex can then write to your other agents.");
    v.kind = ConsentKindView::Messages {
        question,
        command: WireText::cut(COMMAND),
    };
    ServerMsg::ConsentRequest(v)
}

fn asks(question: u64) -> ServerMsg {
    asks_for("codex", "Codex", question)
}

fn withdrawn(question: u64) -> ServerMsg {
    ServerMsg::ConsentWithdrawn {
        adapter: WireText::cut("codex"),
        about: ConsentAbout::Messages { question },
    }
}

fn answers(app: &ClientApp) -> Vec<ClientMsg> {
    let mut sent = app.take_sent();
    sent.retain(|m| matches!(m, ClientMsg::Consent { .. }));
    sent
}

fn answer(question: u64, choice: ConsentChoice) -> ClientMsg {
    ClientMsg::Consent {
        adapter: WireText::cut("codex"),
        about: ConsentAbout::Messages { question },
        choice,
    }
}

/// Whether the question is on screen.
fn is_asked(app: &mut ClientApp) -> bool {
    let out = look(app, WIDE);
    let is = |s: &&Shape| matches!(s, Shape::Text(t) if t.galley.text() == HEADING);
    shapes(&out).iter().any(is)
}

/// The page with its second conversation chosen, after a click on Codex's switch.
fn switched() -> ClientApp {
    let mut app = open(talks(), Vec::new());
    events(&mut app, WIDE, vec![press(Key::ArrowDown)]);
    assert_eq!(heading(&mut app), SECOND);
    click_on(&mut app, WIDE, "Codex: Off");
    app.take_sent();
    app
}

/// Waits until the question takes answers. The arrow that chose the conversation still counts as held, which holds it
/// off for two seconds.
fn armed(app: &mut ClientApp) -> FullOutput {
    for _ in 0..4 {
        look(app, WIDE);
    }
    look(app, WIDE)
}

/// The page is back as it was, and still subscribed.
fn is_back(app: &mut ClientApp, why: &str) {
    assert!(is_open(app), "{why}");
    assert_eq!(heading(app), SECOND, "{why}");
    assert_eq!(subscriptions(app), [] as [bool; 0], "{why}");
}

#[test]
fn every_answer_leads_back_to_the_page() {
    for (button, choice) in [
        (Some("Add"), ConsentChoice::Add),
        (Some("Not now"), ConsentChoice::NotNow),
        (Some("Never"), ConsentChoice::Never),
        (None, ConsentChoice::NotNow),
    ] {
        let mut app = switched();
        app.deliver(asks(4));
        assert!(is_asked(&mut app));
        assert!(!is_open(&app), "it has the page's place");
        let out = armed(&mut app);
        text(&out, COMMAND);
        match button {
            Some(label) => {
                let at = super::super::button(&out, label).center();
                let down = vec![Event::PointerMoved(at), primary(at, true)];
                events(&mut app, WIDE, down);
                events(&mut app, WIDE, vec![primary(at, false)]);
            }
            None => {
                events(&mut app, WIDE, vec![press(Key::Escape)]);
            }
        }
        let why = format!("{button:?}");
        let sent = app.take_sent();
        assert!(sent.contains(&answer(4, choice)), "{why}: {sent:?}");
        let on = |m: &ClientMsg| matches!(m, ClientMsg::SubscribeMessages { .. });
        assert!(!sent.iter().any(on), "{why}: it kept the messages");
        is_back(&mut app, &why);
        // One that comes by itself later does not take the page's place.
        app.deliver(asks(5));
        assert!(!is_asked(&mut app), "{why}");
    }
}

/// What a user types to the page as the question comes up does not answer it.
#[test]
fn keys_do_not_answer_in_the_first_half_second() {
    let mut app = switched();
    app.deliver(asks(1));
    for key in [Key::Enter, Key::Space, Key::Tab, Key::Enter] {
        events(&mut app, WIDE, vec![press(key)]);
    }
    assert_eq!(answers(&app), []);
    armed(&mut app);
    // Nor does a stray Enter later: no button has the keyboard.
    events(&mut app, WIDE, vec![press(Key::Enter)]);
    assert_eq!(answers(&app), []);
    assert!(is_asked(&mut app));
}

#[test]
fn a_question_that_is_taken_back_leads_back_to_the_page() {
    let mut app = switched();
    app.deliver(asks(1));
    assert!(is_asked(&mut app));
    app.deliver(withdrawn(2));
    assert!(is_asked(&mut app), "that was another one");
    app.deliver(withdrawn(1));
    is_back(&mut app, "taken back");
    assert_eq!(answers(&app), []);
    // The user had clicked twice: the second question is for the page too.
    app.deliver(asks(2));
    assert!(is_asked(&mut app));
}

/// An offer comes by itself, and waits until the page is closed.
#[test]
fn an_offer_waits_behind_the_page() {
    let mut app = open(talks(), Vec::new());
    app.deliver(asks(1));
    assert!(is_open(&app) && !is_asked(&mut app));
    // Turning on another kind does not call it up.
    let mut app = switched();
    app.deliver(asks_for("claude-code", "Claude Code", 2));
    assert!(is_open(&app));
    app.deliver(withdrawn(2));
    // A wish to turn it off is none for the question.
    let mut app = open(talks(), Vec::new());
    click_on(&mut app, WIDE, "Claude Code: On");
    app.deliver(asks_for("claude-code", "Claude Code", 3));
    assert!(is_open(&app));
    app.deliver(asks(4));
    events(&mut app, WIDE, vec![press(Key::Escape)]);
    let waited = |app: &ClientApp| match app.dialog.as_ref() {
        Some(Dialog::Consent(c)) => Some(c.view.adapter.to_string()),
        _ => None,
    };
    look(&mut app, WIDE);
    assert_eq!(waited(&app).as_deref(), Some("claude-code"));
}

/// The buttons stay in view in the smallest window, however long the text is.
#[test]
fn the_buttons_are_in_view_in_a_small_window() {
    for size in [WIDE, (240.0, 160.0)] {
        let mut app = switched();
        let ServerMsg::ConsentRequest(mut v) = asks(1) else {
            unreachable!()
        };
        v.path = WireText::cut("/home/u/.claude/settings.json");
        v.addition = WireText::cut("{ \"hooks\": [] }\n".repeat(200));
        v.summary = WireText::cut("It can write to your other agents. ".repeat(20));
        app.deliver(ServerMsg::ConsentRequest(v));
        look(&mut app, size);
        let out = look(&mut app, size);
        for label in ["Add", "Not now", "Never"] {
            let at = super::super::button(&out, label);
            assert!(
                screen(size.0, size.1).contains_rect(at),
                "{label} {size:?}: {at:?}"
            );
        }
    }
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
