//! Where the question about messages is asked, what it says, and what becomes of it.

use super::rig::*;
use witty_agents::AgentCmd;
use witty_core::{
    AdapterId, AgentEvent, AskedAgain, AskedIn, ConsentChoiceCore, GlobalIntegration, TerminalId,
    WindowId,
};
use witty_protocol::{
    AttachTo, ClientMsg, ConsentAbout, ConsentChoice, ConsentKindView, ConsentView, MAX_COMMAND,
    ServerMsg, WireText,
};

use crate::router::RouterMsg;

const COMMAND: &str = "claude mcp add --scope user witty";

fn id(adapter: &str) -> AdapterId {
    AdapterId::new(adapter).expect("adapter id")
}

fn settings(summary: &str) -> GlobalIntegration {
    GlobalIntegration {
        path: "/home/me/.claude/settings.json".into(),
        addition: "{\"hooks\":{}}".into(),
        summary: summary.into(),
    }
}

/// The host asks question `question` about `adapter`.
fn asks(ask: AskedIn, adapter: &str, question: u64) -> AgentEvent {
    AgentEvent::MessagesConsentNeeded {
        ask,
        adapter: id(adapter),
        agent_name: "Claude Code".into(),
        again: None,
        question,
        command: COMMAND.into(),
        settings: Some(settings("A hook and four rules.")),
        file_exists: true,
    }
}

fn in_window(w: u64) -> AskedIn {
    AskedIn::Window(WindowId::from(w))
}

/// The host asks about the activity hook for terminal `t`.
fn asks_about_hooks(t: TerminalId) -> AgentEvent {
    AgentEvent::ConsentNeeded {
        terminal: t,
        adapter: id(CLAUDE),
        agent_name: "Claude Code".into(),
        integration: settings("Hooks."),
        file_exists: true,
    }
}

/// What window `w` was sent about consent since its messages were taken: each request, and each one withdrawn.
fn told(rig: &mut Rig, w: u64) -> (Vec<ConsentView>, Vec<ConsentAbout>) {
    let (mut asked, mut withdrawn) = (Vec::new(), Vec::new());
    for m in rig.h.sent(w) {
        match m {
            ServerMsg::ConsentRequest(v) => asked.push(v),
            ServerMsg::ConsentWithdrawn { adapter, about } => {
                assert_eq!(adapter.as_str(), CLAUDE);
                withdrawn.push(about);
            }
            _ => {}
        }
    }
    (asked, withdrawn)
}

fn messages(question: u64) -> ConsentAbout {
    ConsentAbout::Messages { question }
}

fn dropped(question: u64) -> AgentCmd {
    AgentCmd::MessagesConsentDropped {
        adapter: id(CLAUDE),
        question,
    }
}

/// Two windows with an agent each; what was sent so far is taken.
fn two_windows() -> (Rig, Who, Who) {
    let mut rig = Rig::with(Kept::default(), |cfg| cfg.settings.pause_after = 9);
    let (a, b) = rig.pair();
    rig.h.sent(1);
    rig.h.sent(2);
    rig.cmds.take();
    (rig, a, b)
}

#[test]
fn the_window_that_wants_messages_is_asked_and_shown_everything() {
    let (mut rig, ..) = two_windows();
    rig.event(asks(in_window(2), CLAUDE, 4));
    assert_eq!(told(&mut rig, 1), (vec![], vec![]));
    let (asked, _) = told(&mut rig, 2);
    let [view] = &asked[..] else {
        panic!("one question: {asked:?}")
    };
    assert_eq!(view.about(), messages(4));
    let command = WireText::cut(COMMAND);
    let question = 4;
    assert_eq!(view.kind, ConsentKindView::Messages { question, command });
    assert_eq!(view.path.as_str(), "/home/me/.claude/settings.json");
    assert_eq!(view.addition.as_str(), "{\"hooks\":{}}");
    assert!(view.file_exists);
    let says = view.summary.as_str();
    for part in [
        "write to your other agents and answer them, without asking you each time",
        "After 9 messages between two agents",
        "marked as not coming from you",
        "Messages page of the Overview",
        "A hook and four rules.",
    ] {
        assert!(says.contains(part), "{part:?} in {says:?}");
    }

    rig.h.from(
        2,
        ClientMsg::Consent {
            adapter: WireText::cut(CLAUDE),
            about: messages(4),
            choice: ConsentChoice::Add,
        },
        at(0),
    );
    let answer = AgentCmd::MessagesConsent {
        adapter: id(CLAUDE),
        question: 4,
        choice: ConsentChoiceCore::Add,
    };
    assert_eq!(rig.cmds.take(), [answer]);
    // Answered, so it does not end with its window.
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(2)), at(0));
    assert!(!rig.cmds.take().contains(&dropped(4)));
}

/// It would look like the first question otherwise.
#[test]
fn a_question_asked_again_says_why_first() {
    let (mut rig, ..) = two_windows();
    let first = |rig: &mut Rig, why| {
        let mut ev = asks(in_window(1), CLAUDE, 1);
        if let AgentEvent::MessagesConsentNeeded { again, .. } = &mut ev {
            *again = why;
        }
        rig.event(ev);
        let says = told(rig, 1).0.remove(0).summary;
        says.lines().next().expect("a line").to_owned()
    };
    assert_eq!(
        first(&mut rig, Some(AskedAgain::Changed)),
        "Messages were on for Claude Code. What Witty set up no longer matches, so they are off until you answer."
    );
    assert_eq!(
        first(&mut rig, Some(AskedAgain::MaybeOff)),
        "Messages were on for Claude Code. If you turned them off since, that may not be saved, so they are off until \
         you answer."
    );
    assert_eq!(
        first(&mut rig, Some(AskedAgain::Earlier)),
        "Messages were on for Claude Code. They are off until you answer."
    );
    assert!(first(&mut rig, None).starts_with("Claude Code can then write"));
}

#[test]
fn an_offer_goes_to_the_window_with_the_terminal() {
    let (mut rig, _, b) = two_windows();
    rig.event(asks(AskedIn::Terminal(b.terminal), CLAUDE, 1));
    assert_eq!(told(&mut rig, 1).0.len(), 0);
    assert_eq!(told(&mut rig, 2).0.len(), 1);
    // The window goes without an answer: it is not kept for another one.
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(2)), at(0));
    assert!(rig.cmds.take().contains(&dropped(1)));
}

#[test]
fn a_question_that_no_window_can_show_is_dropped() {
    let (mut rig, ..) = two_windows();
    rig.event(asks(in_window(7), CLAUDE, 1));
    rig.event(asks(AskedIn::Terminal(TerminalId::from(999)), CLAUDE, 2));
    // Nor is one cut to what fits: the user sees all of it.
    let long = AgentEvent::MessagesConsentNeeded {
        ask: in_window(1),
        adapter: id(CLAUDE),
        agent_name: "Claude Code".into(),
        again: None,
        question: 3,
        command: "x".repeat(MAX_COMMAND + 1),
        settings: None,
        file_exists: false,
    };
    rig.event(long);
    assert_eq!(told(&mut rig, 1), (vec![], vec![]));
    let dropped_ = rig.cmds.take().into_iter();
    let dropped_ = dropped_.filter(|c| !matches!(c, AgentCmd::OfferMessages { .. }));
    assert_eq!(
        dropped_.collect::<Vec<_>>(),
        [dropped(1), dropped(2), dropped(3)]
    );
}

fn offers(rig: &Rig) -> Vec<Vec<TerminalId>> {
    let offers = rig.cmds.take().into_iter().filter_map(|c| match c {
        AgentCmd::OfferMessages { shown } => Some(shown),
        _ => None,
    });
    offers.collect()
}

/// After an upgrade the host asks before the windows are back.
#[test]
fn what_no_window_could_show_is_asked_once_one_has_the_terminal() {
    let mut rig = Rig::new();
    let who = rig.open(CLAUDE, 1);
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(1)), at(0));
    rig.cmds.take();
    rig.event(asks(AskedIn::Terminal(who.terminal), CLAUDE, 1));
    assert_eq!(rig.cmds.take(), [dropped(1)]);

    // The host knows which agents are in a window's terminals.
    let other = rig.open(CODEX, 2);
    assert_eq!(offers(&rig), [vec![other.terminal]]);
    let workspace = rig
        .h
        .r
        .model
        .workspace_of(who.terminal)
        .expect("its workspace");
    rig.h.attach(3, AttachTo::Workspace(workspace.into()));
    assert_eq!(offers(&rig), [vec![who.terminal]]);
    rig.event(asks(AskedIn::Terminal(who.terminal), CLAUDE, 2));
    assert_eq!(told(&mut rig, 3).0.len(), 1);

    // It was asked: a further window changes nothing.
    rig.open(CODEX, 4);
    assert_eq!(offers(&rig), Vec::<Vec<TerminalId>>::new());
}

/// The host asks in its newest agent, and other windows are open: it hears which agents they show.
#[test]
fn a_question_that_no_window_could_show_can_be_asked_in_the_open_ones() {
    let (mut rig, a, b) = two_windows();
    let hidden = rig.open(CLAUDE, 3);
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(3)), at(0));
    rig.cmds.take();
    rig.event(asks(AskedIn::Terminal(hidden.terminal), CLAUDE, 1));
    let shown = vec![a.terminal, b.terminal];
    assert_eq!(
        rig.cmds.take(),
        [dropped(1), AgentCmd::OfferMessages { shown }]
    );
}

/// The user wanted to see it, and then closed the window: Witty does not ask by itself for that.
#[test]
fn a_question_the_user_asked_for_is_not_offered_to_the_next_window() {
    let (mut rig, ..) = two_windows();
    rig.event(asks(in_window(1), CLAUDE, 1));
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(1)), at(0));
    assert!(rig.cmds.take().contains(&dropped(1)));
    rig.open(CLAUDE, 3);
    assert_eq!(offers(&rig), Vec::<Vec<TerminalId>>::new());
}

/// It would be dropped in each window again.
#[test]
fn a_question_that_is_too_long_is_not_offered_to_the_next_window() {
    let (mut rig, a, _) = two_windows();
    let mut long = asks(AskedIn::Terminal(a.terminal), CLAUDE, 1);
    if let AgentEvent::MessagesConsentNeeded { command, .. } = &mut long {
        *command = "x".repeat(MAX_COMMAND + 1);
    }
    rig.event(long);
    assert_eq!(rig.cmds.take(), [dropped(1)]);
    rig.open(CLAUDE, 3);
    assert_eq!(offers(&rig), Vec::<Vec<TerminalId>>::new());
}

/// The user closes the window with the question in it.
#[test]
fn a_question_that_went_with_its_window_is_offered_to_the_next() {
    let (mut rig, a, _) = two_windows();
    rig.event(asks(AskedIn::Terminal(a.terminal), CLAUDE, 1));
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(1)), at(0));
    assert_eq!(offers(&rig), Vec::<Vec<TerminalId>>::new());
    let next = rig.open(CLAUDE, 3);
    assert_eq!(offers(&rig), [vec![next.terminal]]);
}

/// Two questions about one kind never stand on screen at once.
#[test]
fn a_new_question_takes_the_place_of_the_one_before() {
    let (mut rig, a, _) = two_windows();
    rig.event(asks_about_hooks(a.terminal));
    assert_eq!(told(&mut rig, 1).0.len(), 1);
    rig.event(asks(in_window(2), CLAUDE, 1));
    assert_eq!(told(&mut rig, 1), (vec![], vec![ConsentAbout::Activity]));
    rig.event(asks(in_window(1), CLAUDE, 2));
    let (asked, withdrawn) = told(&mut rig, 2);
    assert_eq!((asked.len(), withdrawn), (1, vec![messages(1)]));
    let (asked, withdrawn) = told(&mut rig, 1);
    assert_eq!((asked.len(), withdrawn), (1, vec![]));
    // The one about the hooks is not kept for later either.
    rig.h.msg(RouterMsg::ClientGone(WindowId::from(1)), at(0));
    assert_eq!(told(&mut rig, 2), (vec![], vec![]));
}

/// Another window says no while the question is open.
#[test]
fn turning_messages_off_withdraws_the_question() {
    let (mut rig, ..) = two_windows();
    rig.h.r.poll_status();
    rig.cmds.take();
    rig.event(asks(in_window(1), CLAUDE, 1));
    let off = ClientMsg::SetAgentMessages {
        adapter: WireText::cut(CLAUDE),
        on: false,
    };
    rig.h.from(2, off, at(0));
    assert_eq!(told(&mut rig, 1).1, [messages(1)]);
    let off = AgentCmd::TurnMessagesOff {
        adapter: id(CLAUDE),
    };
    assert_eq!(rig.cmds.take(), [off]);
}
