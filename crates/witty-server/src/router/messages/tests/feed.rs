//! What windows are told of the messages: each terminal's own part and what needs the user, and the feed for a window
//! that subscribed.

use std::time::Duration;

use super::rig::*;
use witty_agents::{AgentCmd, ControlClient, ControlReply};
use witty_core::messaging::{Delivery, MAX_KEPT_MESSAGES, PairStop, PartyId};
use witty_core::{AgentEvent, MessagingChange, TerminalId as CoreId, WindowId, WorkspaceId};
use witty_protocol::{
    AgentMessageView, AttachTo, AttentionView, ClientMsg, DeliveryView, KindChangeView, KindView,
    LaunchSpec, MAX_MESSAGES_PART, MessagesStateView, MessagesView, PairView, ServerMsg,
    StatusView, TerminalView, UndeliveredView, WireName, WireText, WireVec,
};

/// One [`ServerMsg::AgentMessages`].
#[derive(Debug, PartialEq)]
struct Part {
    reset: bool,
    messages: Vec<AgentMessageView>,
    dropped: Vec<u64>,
    pairs: Vec<PairView>,
    kinds: Vec<KindView>,
}

impl Part {
    fn ids(&self) -> Vec<u64> {
        self.messages.iter().map(|m| m.id).collect()
    }
}

/// The parts of the feed window `w` was sent since its last messages were taken.
fn feed(rig: &mut Rig, w: u64) -> Vec<Part> {
    let sent = rig.h.sent(w).into_iter().filter_map(|m| match m {
        ServerMsg::AgentMessages {
            reset,
            messages,
            dropped,
            pairs,
            kinds,
        } => Some(Part {
            reset,
            messages: messages.into_vec(),
            dropped: dropped.into_vec(),
            pairs: pairs.into_vec(),
            kinds: kinds.into_vec(),
        }),
        _ => None,
    });
    sent.collect()
}

fn subscribe(rig: &mut Rig, w: u64, on: bool) {
    rig.h.from(w, ClientMsg::SubscribeMessages { on }, at(0));
}

/// `n` messages from Dashboards to Price API, which reads them as they come.
fn exchange(rig: &mut Rig, a: Who, b: Who, n: usize) {
    for _ in 0..n {
        rig.sent(a, "Price API", at(0));
        rig.read(b);
    }
}

/// A router whose pairs are not asked about for a long time.
fn talkative() -> Rig {
    Rig::with(Kept::default(), |cfg| cfg.settings.pause_after = 200)
}

/// Terminal `t` in the last view window `w` was sent since its messages were taken, if it was sent one.
fn shown(rig: &mut Rig, w: u64, t: CoreId) -> Option<TerminalView> {
    let sent = rig.h.sent(w).into_iter().rev();
    let mut views = sent.filter_map(|m| match m {
        ServerMsg::Workspace(v) => Some(v),
        _ => None,
    });
    let view = views.next()?;
    view.terminals.iter().find(|v| v.id == t.into()).cloned()
}

fn messages_of(v: &TerminalView) -> &MessagesView {
    &v.agent.as_ref().expect("an agent").messages
}

/// Dashboards asks the user whether it may go on with Price API.
fn asking(rig: &mut Rig) -> (Who, Who, ControlClient) {
    let (a, b) = rig.pair();
    exchange(rig, a, b, 6);
    let mut c = rig.message(a, "Price API", at(1000));
    assert!(matches!(recv(&mut c), ControlReply::Ask { .. }));
    (a, b, c)
}

fn party(p: u64) -> PartyId {
    PartyId::from(p)
}

#[test]
fn a_subscriber_gets_every_message_then_changes() {
    let mut rig = talkative();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 40);
    subscribe(&mut rig, 1, true);
    let parts = feed(&mut rig, 1);
    let resets: Vec<bool> = parts.iter().map(|p| p.reset).collect();
    assert_eq!(resets, [true, false]);
    let ids: Vec<Vec<u64>> = parts.iter().map(Part::ids).collect();
    // The newest first: a window can draw between two parts, and shows the newest from the first on.
    let rest = 40 - u64::try_from(MAX_MESSAGES_PART).expect("small");
    assert_eq!(
        ids,
        [
            (rest + 1..=40).rev().collect::<Vec<_>>(),
            (1..=rest).rev().collect::<Vec<_>>()
        ]
    );
    let first = &parts[0].messages[0];
    assert_eq!(first.from.name, "Dashboards");
    assert_eq!(first.from.agent, "Claude Code");
    assert_eq!(first.from.term, Some(a.terminal.into()));
    assert_eq!(first.to.name, "Price API");
    assert_eq!(
        (first.text.as_str(), &first.state),
        ("hello", &DeliveryView::Read)
    );
    let kind = |adapter, name| KindView {
        adapter: WireText::cut(adapter),
        name: WireName::cut(name),
        on: true,
        change: None,
    };
    let kinds = [kind(CLAUDE, "Claude Code"), kind(CODEX, "Codex")];
    assert!(parts.iter().all(|p| p.kinds == kinds && p.pairs.is_empty()));

    // From now on only what changes: the new message, then its new state.
    rig.sent(a, "Price API", at(0));
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("one change is one part")
    };
    assert_eq!((part.reset, part.ids()), (false, vec![41]));
    assert_eq!(part.messages[0].state, DeliveryView::Waiting);
    rig.read(b);
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("one change is one part")
    };
    assert_eq!((part.reset, part.ids()), (false, vec![41]));
    assert_eq!(part.messages[0].state, DeliveryView::Read);
    // A turn that changes nothing sends nothing.
    rig.h.tick(at(10));
    assert_eq!(feed(&mut rig, 1), []);
}

/// Turning messages on or off takes seconds, and the window says so meanwhile.
#[test]
fn a_kind_says_what_is_being_done_about_it() {
    let mut rig = Rig::new();
    rig.pair();
    subscribe(&mut rig, 1, true);
    feed(&mut rig, 1);
    let mut told = |state: bool, doing: Option<MessagingChange>| {
        let mut ev = messaging(CODEX, state);
        if let AgentEvent::Messaging { change, .. } = &mut ev {
            *change = doing;
        }
        rig.event(ev);
        let parts = feed(&mut rig, 1);
        let kind = parts.last()?.kinds.iter().find(|k| k.name == "Codex")?;
        Some((kind.on, kind.change))
    };
    let off = told(false, Some(MessagingChange::TurningOff));
    assert_eq!(off, Some((false, Some(KindChangeView::TurningOff))));
    assert_eq!(told(false, None), Some((false, None)));
    let on = told(false, Some(MessagingChange::TurningOn));
    assert_eq!(on, Some((false, Some(KindChangeView::TurningOn))));
    assert_eq!(told(true, None), Some((true, None)));
}

#[test]
fn an_unsubscribed_window_gets_none() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 2);
    assert_eq!(feed(&mut rig, 1), []);
    assert_eq!(rig.h.r.messages.feeds_built(), 0, "nobody asked for it");

    // The other window's subscription is its own, and ends.
    subscribe(&mut rig, 2, true);
    rig.sent(a, "Price API", at(0));
    assert_eq!(feed(&mut rig, 1), []);
    assert_eq!(feed(&mut rig, 2).len(), 2);
    subscribe(&mut rig, 2, false);
    let built = rig.h.r.messages.feeds_built();
    rig.sent(a, "Price API", at(0));
    assert_eq!(feed(&mut rig, 2), []);
    assert_eq!(rig.h.r.messages.feeds_built(), built);
}

/// A subscriber gets everything again each time it asks, one that did not ask again does not.
#[test]
fn each_subscription_starts_over() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    // Nothing yet is said too.
    subscribe(&mut rig, 1, true);
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("an empty feed is one part")
    };
    assert_eq!(
        (part.reset, part.ids(), part.kinds.len()),
        (true, vec![], 2)
    );
    exchange(&mut rig, a, b, 2);
    feed(&mut rig, 1);
    subscribe(&mut rig, 1, true);
    subscribe(&mut rig, 2, true);
    for w in [1, 2] {
        let [part] = &feed(&mut rig, w)[..] else {
            panic!("one part")
        };
        assert_eq!((part.reset, part.ids()), (true, vec![2, 1]), "window {w}");
        rig.h.sent(w);
    }
    subscribe(&mut rig, 2, true);
    assert_eq!(feed(&mut rig, 1), []);
    assert_eq!(feed(&mut rig, 2).len(), 1);
}

#[test]
fn an_empty_window_subscribes_and_the_tray_does_not() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 1);
    rig.h.attach(7, AttachTo::Overview);
    rig.h.attach(8, AttachTo::Tray { launch_token: None });
    for (w, parts) in [(7, 1), (8, 0)] {
        subscribe(&mut rig, w, true);
        assert_eq!(feed(&mut rig, w).len(), parts, "connection {w}");
    }
    rig.h.from(
        8,
        ClientMsg::SetPairStopped {
            a: 1,
            b: 2,
            stopped: true,
        },
        at(0),
    );
    assert_eq!(feed(&mut rig, 7), []);
    rig.h.from(
        7,
        ClientMsg::SetPairStopped {
            a: 1,
            b: 2,
            stopped: true,
        },
        at(0),
    );
    assert_eq!(feed(&mut rig, 7).len(), 1);
}

/// Who wrote a message is known by the last view of that agent, so a new name needs one of its messages only.
#[test]
fn a_renamed_agent_sends_one_of_its_messages_again() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 3);
    subscribe(&mut rig, 1, true);
    feed(&mut rig, 1);
    let title = |title: &str| AgentEvent::Title {
        terminal: b.terminal,
        title: title.to_owned(),
    };
    rig.event(title("Treasure"));
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("one part")
    };
    assert_eq!((part.reset, part.ids()), (false, vec![3]));
    assert_eq!(part.messages[0].to.name, "Treasure");
    // The mark that turns while it works is no new name.
    rig.event(title("✳ Treasure"));
    assert_eq!(feed(&mut rig, 1), []);
    // Its terminal closes: the view says so.
    rig.h.from(
        2,
        ClientMsg::CloseTerminal {
            term: b.terminal.into(),
        },
        at(0),
    );
    let last = feed(&mut rig, 1).pop().expect("a part");
    assert_eq!(last.messages[0].to.term, None);
}

#[test]
fn a_message_no_longer_kept_leaves_the_feed() {
    let mut rig = talkative();
    let (a, b) = rig.pair();
    let now = rig.h.r.now.unix_ms;
    let send = |rig: &mut Rig| {
        let m = &mut rig.h.r.messages;
        let [from, to] = [a, b].map(|w| m.mailbox.party_at(w.terminal).expect("open").id);
        m.mailbox.set_pair_stopped(from, to, true);
        m.mailbox.set_pair_stopped(from, to, false);
        m.mailbox.send(from, to, "x".into(), now).expect("sent");
        m.mailbox.read(to);
    };
    for _ in 0..MAX_KEPT_MESSAGES {
        send(&mut rig);
    }
    subscribe(&mut rig, 1, true);
    let parts = feed(&mut rig, 1);
    assert_eq!(parts.len(), MAX_KEPT_MESSAGES.div_ceil(MAX_MESSAGES_PART));
    send(&mut rig);
    rig.h.tick(at(0));
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("one part")
    };
    let newest = u64::try_from(MAX_KEPT_MESSAGES).expect("small") + 1;
    assert_eq!((part.ids(), &part.dropped[..]), (vec![newest], &[1][..]));
}

/// The receiver gets what was written; the user's view of it cannot turn or hide any of its row.
#[test]
fn a_text_is_shown_clean_and_kept_as_it_was() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let text = "pay\u{202e}lla\u{1b}[2J\nnow";
    let now = rig.h.r.now.unix_ms;
    let m = &mut rig.h.r.messages;
    let [from, to] = [a, b].map(|w| m.mailbox.party_at(w.terminal).expect("open").id);
    m.mailbox.send(from, to, text.into(), now).expect("sent");
    subscribe(&mut rig, 1, true);
    let parts = feed(&mut rig, 1);
    assert_eq!(parts[0].messages[0].text, "paylla[2J\nnow");
    assert_eq!(rig.read(b)[0].text, text);
}

#[test]
fn asking_counts_as_needs_you_until_answered() {
    let mut rig = Rig::new();
    let (a, b, mut c) = asking(&mut rig);
    let r = &rig.h.r;
    let status = r.status.board().status(a.terminal);
    let of_a: WorkspaceId = r.model.workspace_of(a.terminal).expect("workspace");
    assert_eq!(r.needs_you_count(), 1);
    assert_eq!(
        r.needs_you_by_workspace().into_iter().collect::<Vec<_>>(),
        [(of_a, 1)]
    );

    let sent = rig.h.sent(1);
    assert!(sent.contains(&ServerMsg::NeedsYou { count: 1 }), "{sent:?}");
    let ServerMsg::Workspace(view) = sent
        .iter()
        .rfind(|m| matches!(m, ServerMsg::Workspace(_)))
        .expect("a view")
    else {
        unreachable!()
    };
    let view = &view.terminals[0];
    assert_eq!(messages_of(view).asking.as_deref(), Some("Price API"));
    assert_eq!(view.status, status.into(), "the status is what it was");
    assert_ne!(view.status, StatusView::NeedsYou);
    assert!(view.needs_user());
    // The receiver is not asked anything.
    let other = shown(&mut rig, 2, b.terminal).expect("its count changed");
    assert_eq!(messages_of(&other).asking, None);

    // Muted terminals are left out, and only of the count.
    let attention = |attention| ClientMsg::SetAttention {
        term: a.terminal.into(),
        attention,
    };
    rig.h.from(1, attention(AttentionView::Muted), at(1000));
    assert_eq!(rig.h.r.needs_you_count(), 0);
    assert!(rig.h.sent(1).contains(&ServerMsg::NeedsYou { count: 0 }));
    rig.h.from(1, attention(AttentionView::Normal), at(1000));
    assert_eq!(rig.h.r.needs_you_count(), 1);
    assert_eq!(rig.h.r.status.board().status(a.terminal), status);
    rig.h.sent(1);

    rig.answer(&mut c, "accept", Duration::from_secs(4), at(5000));
    assert_eq!(rig.h.r.needs_you_count(), 0);
    let view = shown(&mut rig, 1, a.terminal).expect("a view");
    assert_eq!(messages_of(&view).asking, None);
    assert!(!view.needs_user());
}

/// A tab says what its terminals' rows say: it needs the user while one of its agents asks, in the window and in the
/// Overview.
#[test]
fn a_tab_needs_the_user_while_its_agent_asks() {
    let mut rig = Rig::new();
    let (a, _, mut c) = asking(&mut rig);
    let tabs = |rig: &mut Rig| {
        let sent = rig.h.sent(1).into_iter().rev();
        let mut views = sent.filter_map(|m| match m {
            ServerMsg::Workspace(v) => Some(v.tabs[0].status),
            _ => None,
        });
        let r = &rig.h.r;
        let overview = r.overview_now();
        let of_a = r.model.workspace_of(a.terminal).expect("workspace").into();
        let listed = overview.workspaces.iter().find(|w| w.id == of_a);
        let listed = listed.expect("listed").tabs[0].status;
        (views.next(), listed)
    };
    let asks = StatusView::NeedsYou;
    assert_eq!(tabs(&mut rig), (Some(asks), asks));

    rig.answer(&mut c, "accept", Duration::from_secs(4), at(5000));
    let own = rig.h.r.status.board().status(a.terminal).into();
    assert_ne!(own, asks);
    assert_eq!(tabs(&mut rig), (Some(own), own));
}

/// However a question ends, nothing says that it is open.
#[test]
fn a_question_that_ends_in_any_way_asks_no_more() {
    type End = fn(&mut Rig, Who, &mut Option<ControlClient>);
    let ends: [(&str, End); 7] = [
        ("the user says no", |rig, _, c| {
            let c = c.as_mut().expect("open");
            rig.answer(c, "decline", Duration::from_secs(4), at(5000));
        }),
        ("its connection ends", |rig, _, c| {
            drop(c.take());
            let ends = rig
                .h
                .r
                .messages
                .question_ends()
                .next()
                .expect("open")
                .clone();
            ends.recv_timeout(crate::router::test_support::LIVENESS)
                .expect_err("it ends");
            rig.h.tick(at(5000));
        }),
        ("the terminal closes", |rig, a, _| {
            let term = a.terminal.into();
            rig.h.from(1, ClientMsg::CloseTerminal { term }, at(5000));
        }),
        ("the agent exits", |rig, a, _| {
            rig.process(a, None);
        }),
        ("messages are turned off for its kind", |rig, _, _| {
            rig.event(messaging(CLAUDE, false));
        }),
        ("messages are turned off in its terminal", |rig, a, _| {
            let term = a.terminal.into();
            rig.h.from(
                1,
                ClientMsg::SetTerminalMessages { term, on: false },
                at(5000),
            );
        }),
        ("an upgrade takes over", |rig, _, _| {
            let _saved = rig.h.r.leave_messages();
            rig.h.tick(at(5000));
        }),
    ];
    for (how, end) in ends {
        let mut rig = Rig::new();
        let (a, _b, c) = asking(&mut rig);
        rig.h.attach(7, AttachTo::Overview);
        subscribe(&mut rig, 7, true);
        let asked = PairView {
            a: 1,
            b: 2,
            stopped: false,
            asking: Some(a.terminal.into()),
            without_user: Some(6),
        };
        assert_eq!(feed(&mut rig, 7)[0].pairs, [asked]);
        assert_eq!(rig.h.r.needs_you_count(), 1);
        end(&mut rig, a, &mut Some(c));
        assert_eq!(rig.h.r.needs_you_count(), 0, "{how}");
        let sent = rig.h.sent(7);
        let last = sent.iter().rev().find_map(|m| match m {
            ServerMsg::AgentMessages { pairs, .. } => Some(pairs),
            _ => None,
        });
        assert!(
            last.expect("a part").iter().all(|p| p.asking.is_none()),
            "{how}"
        );
        let overview = sent.iter().rev().find_map(|m| match m {
            ServerMsg::Overview(o) => Some(o),
            _ => None,
        });
        let mut terminals = overview
            .expect("an Overview")
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter().flat_map(|t| &t.terminals));
        assert!(terminals.all(|t| !t.view.needs_user()), "{how}");
    }
}

/// Behind the shell nobody can see or answer the question, and no view has the agent.
#[test]
fn a_question_behind_the_shell_does_not_count() {
    let mut rig = Rig::new();
    let (a, _b, _c) = asking(&mut rig);
    let terminal = a.terminal;
    rig.event(AgentEvent::Background {
        terminal,
        running: true,
    });
    rig.event(AgentEvent::Ended { terminal });
    assert_eq!(rig.h.r.needs_you_count(), 0);
    rig.event(AgentEvent::Background {
        terminal,
        running: false,
    });
    rig.detect(a, "Dashboards");
    assert_eq!(rig.h.r.needs_you_count(), 1, "back in front");
}

#[test]
fn a_terminals_view_says_what_its_agent_has_to_do_with_messages() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    let of = |rig: &mut Rig, w: Who| {
        let v = shown(rig, w.window, w.terminal).expect("a view");
        let m = messages_of(&v);
        (m.count, m.state.clone())
    };
    assert_eq!(of(&mut rig, a), (0, MessagesStateView::On));
    rig.sent(a, "Price API", at(0));
    assert_eq!(of(&mut rig, a), (1, MessagesStateView::On));
    let term = a.terminal.into();
    rig.h
        .from(2, ClientMsg::SetTerminalMessages { term, on: false }, at(0));
    assert_eq!(of(&mut rig, a), (1, MessagesStateView::TurnedOff));
    rig.h
        .from(1, ClientMsg::SetTerminalMessages { term, on: true }, at(0));
    assert_eq!(of(&mut rig, a), (1, MessagesStateView::On));
    rig.event(messaging(CLAUDE, false));
    assert_eq!(of(&mut rig, a), (1, MessagesStateView::Off));

    // Codex is told by its session.
    let c = rig.agent(CODEX, 3, "Tags");
    assert_eq!(of(&mut rig, c), (0, MessagesStateView::On));
    let terminal = c.terminal;
    rig.event(AgentEvent::SessionCleared { terminal });
    let (_, state) = of(&mut rig, c);
    let MessagesStateView::NotYet { why } = state else {
        panic!("{state:?}")
    };
    assert!(
        why.starts_with("Witty can't tell which session this is.") && why.contains("/rename"),
        "{why}"
    );
}

/// A Claude Code that a profile started in window `window`, titled `title`.
fn started_as_a_program(rig: &mut Rig, window: u64, title: &str) -> Who {
    let program = LaunchSpec {
        command: WireVec::cut(vec![WireText::cut("claude")]),
        ..LaunchSpec::default()
    };
    rig.h.attach_launching(window, AttachTo::Default, program);
    let terminals = rig.h.r.connections.terms_of(WindowId::from(window));
    let who = Who {
        adapter: CLAUDE,
        window,
        terminal: *terminals.last().expect("a terminal"),
        pid: 100 + u32::try_from(window).expect("a small number"),
    };
    rig.detect(who, title);
    who
}

/// The command goes on with the session, and the user learns where they can type it.
#[test]
fn an_agent_that_started_too_early_needs_a_restart() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let state = |rig: &mut Rig, w: Who| {
        shown(rig, w.window, w.terminal).map(|v| messages_of(&v).state.clone())
    };
    let restart = |command: &str, other_tab| {
        Some(MessagesStateView::NeedsRestart {
            command: WireText::cut(command.to_owned()),
            other_tab,
        })
    };
    let needs = |w: Who, needed| AgentEvent::NeedsRestart {
        terminal: w.terminal,
        needed,
    };
    rig.h.sent(1);
    rig.event(needs(a, true));
    assert_eq!(state(&mut rig, a), restart("again s-101", false));
    // A session in which nothing was said yet cannot be resumed.
    let conversation = |exists| AgentEvent::Conversation {
        terminal: a.terminal,
        session: a.session(),
        exists,
    };
    rig.event(conversation(false));
    assert_eq!(state(&mut rig, a), restart("again none", false));
    rig.event(conversation(true));
    assert_eq!(state(&mut rig, a), restart("again s-101", false));
    // Another process of the kind can need it as well: the host tells only what changes.
    rig.process(a, None);
    rig.process(a, Some(a.process()));
    assert_eq!(state(&mut rig, a), restart("again none", false));
    rig.event(needs(a, false));
    assert_eq!(state(&mut rig, a), Some(MessagesStateView::On));

    // A terminal that was started for the agent ends with it.
    let b = started_as_a_program(&mut rig, 2, "Price API");
    rig.event(needs(b, true));
    assert_eq!(state(&mut rig, b), restart("again s-102", true));
}

/// The agents that list it learn what its user can do, and may write to it all the same.
#[test]
fn the_list_says_how_an_agent_that_started_too_early_starts_again() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.event(AgentEvent::NeedsRestart {
        terminal: b.terminal,
        needed: true,
    });
    let row = &rig.list(a)[0];
    assert!(row.can_receive);
    assert_eq!(
        row.reason.as_deref(),
        Some(
            "It started before messages were turned on, so a message waits until it starts again. The user has to \
             exit it, then run this in the same tab: again s-102"
        )
    );
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
    rig.event(AgentEvent::NeedsRestart {
        terminal: b.terminal,
        needed: false,
    });
    assert_eq!(rig.list(a)[0].reason, None);

    let c = started_as_a_program(&mut rig, 3, "Tags");
    rig.event(AgentEvent::NeedsRestart {
        terminal: c.terminal,
        needed: true,
    });
    let rows = rig.list(a);
    let reason = rows[1].reason.as_deref().expect("a reason");
    assert!(
        reason.ends_with("The user has to close it, then run this in another tab: again s-103"),
        "{reason}"
    );
}

/// A user who never turned them on sees none of this.
#[test]
fn with_messages_off_no_window_is_told_anything() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 1);
    for kind in [CLAUDE, CODEX] {
        rig.event(messaging(kind, false));
    }
    rig.h.sent(1);
    for kind in [CLAUDE, CODEX] {
        rig.event(messaging(kind, false));
    }
    rig.h.tick(at(10));
    assert_eq!(rig.h.sent(1), []);
    let c = rig.agent(CLAUDE, 3, "Tags");
    let v = shown(&mut rig, 3, c.terminal).expect("a view");
    assert_eq!(messages_of(&v), &MessagesView::default());
    assert_eq!(rig.h.r.needs_you_count(), 0);
}

#[test]
fn a_window_stops_a_pair_and_lets_it_go_on() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 6);
    subscribe(&mut rig, 1, true);
    feed(&mut rig, 1);
    let stop = |stopped| ClientMsg::SetPairStopped {
        a: 2,
        b: 1,
        stopped,
    };
    rig.h.from(1, stop(true), at(0));
    let stopped = PairView {
        a: 1,
        b: 2,
        stopped: true,
        asking: None,
        without_user: None,
    };
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("one part")
    };
    assert_eq!((part.ids(), &part.pairs[..]), (vec![], &[stopped][..]));
    // Only here is it lifted: not by the user's Enter in either terminal.
    rig.enter(a, at(0));
    rig.enter(b, at(0));
    let kept = rig.h.r.messages.mailbox.pairs().next().copied();
    assert_eq!(kept.and_then(|p| p.stopped), Some(PairStop::View));
    assert_eq!(
        code(recv(&mut rig.message(a, "Price API", at(0)))),
        "stopped"
    );
    rig.h.from(1, stop(false), at(0));
    assert_eq!(feed(&mut rig, 1).pop().expect("a part").pairs, []);
    // The count starts again too.
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.count(), [1]);
    // Agents that do not exist.
    rig.h.from(
        1,
        ClientMsg::SetPairStopped {
            a: 0,
            b: 99,
            stopped: true,
        },
        at(0),
    );
    assert_eq!(rig.count(), [1]);
}

#[test]
fn a_window_discards_an_unread_message_only() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    exchange(&mut rig, a, b, 1);
    rig.sent(a, "Price API", at(0));
    subscribe(&mut rig, 1, true);
    feed(&mut rig, 1);
    rig.h.from(1, ClientMsg::DiscardMessage { id: 1 }, at(0));
    assert_eq!(feed(&mut rig, 1), [], "it was read");
    rig.h.from(1, ClientMsg::DiscardMessage { id: 2 }, at(0));
    let [part] = &feed(&mut rig, 1)[..] else {
        panic!("one part")
    };
    assert_eq!(part.ids(), [2]);
    let state = DeliveryView::Failed(UndeliveredView::Discarded);
    assert_eq!(part.messages[0].state, state);
    assert_eq!(rig.read(b).len(), 0);
    assert_eq!(rig.read(a).len(), 0, "its sender is not told");
}

/// No view says that the user stopped a message whose sender left while they were asked.
#[test]
fn a_message_that_was_held_is_not_blamed_on_the_user() {
    let mut rig = Rig::new();
    let (a, _b, _c) = asking(&mut rig);
    subscribe(&mut rig, 2, true);
    rig.process(a, None);
    let last = feed(&mut rig, 2).pop().expect("a part");
    let state = DeliveryView::Failed(UndeliveredView::AgentExited);
    assert_eq!(last.messages[0].state, state);
    let kept = rig
        .h
        .r
        .messages
        .mailbox
        .messages()
        .last()
        .map(|m| m.state.clone());
    assert!(matches!(kept, Some(Delivery::Failed(_))));
}

/// The agent host answers for a kind: the router does not change it on a window's word. A wish for messages names the
/// window, for that is asked.
#[test]
fn a_wish_for_a_kind_goes_to_the_agent_host() {
    let mut rig = Rig::new();
    let wish = |adapter: &str, on| ClientMsg::SetAgentMessages {
        adapter: WireText::cut(adapter.to_owned()),
        on,
    };
    rig.open(CLAUDE, 1);
    rig.cmds.take();
    for (adapter, on) in [(CLAUDE, false), (CODEX, true), ("nobody", true), ("", true)] {
        rig.h.from(1, wish(adapter, on), at(0));
    }
    let id = |id| witty_core::AdapterId::new(id).expect("adapter id");
    let claude = id(CLAUDE);
    let wishes = [
        AgentCmd::TurnMessagesOff {
            adapter: claude.clone(),
        },
        AgentCmd::AskMessages {
            adapter: id(CODEX),
            window: WindowId::from(1),
        },
    ];
    let sent = rig.cmds.take();
    let about = |c: &AgentCmd| matches!(c, AgentCmd::Foreground { .. });
    let (foreground, rest): (Vec<_>, Vec<_>) = sent.iter().cloned().partition(about);
    assert_eq!(rest, wishes);
    // The setup names the program that runs in the terminal, so the host is told what does before it is asked.
    assert!(
        foreground.len() == 1 && about(&sent[0]),
        "the one terminal, first and once: {sent:?}"
    );
    assert!(rig.h.r.messages.kinds.get(&claude).is_some_and(|k| k.on));
}

/// The setting is the terminal's, and an agent that was seen in no terminal of that id changes nothing.
#[test]
fn turning_a_terminal_off_stops_its_messages() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let set = |t: CoreId, on| ClientMsg::SetTerminalMessages { term: t.into(), on };
    rig.h.from(1, set(b.terminal, false), at(0));
    rig.h.from(1, set(CoreId::from(999), false), at(0));
    assert_eq!(
        code(recv(&mut rig.message(a, "Price API", at(0)))),
        "turned_off"
    );
    let mailbox = &rig.h.r.messages.mailbox;
    assert!(mailbox.party(party(1)).is_some_and(|p| p.enabled));
    rig.h.from(1, set(b.terminal, true), at(0));
    rig.sent(a, "Price API", at(0));
}

/// A session that is seen again makes two agents one, under the older id. A question that is open then is about that one:
/// it names the agent, and its pair is one of agents that the messages name.
#[test]
fn a_question_follows_an_agent_that_becomes_another() {
    for joined in ["receiver", "sender"] {
        let mut rig = Rig::new();
        let old = rig.agent(CLAUDE, 3, "Old API");
        rig.process(old, None);
        let (a, b, mut c) = asking(&mut rig);
        subscribe(&mut rig, 2, true);
        assert_eq!(
            feed(&mut rig, 2)[0].pairs[0].asking,
            Some(a.terminal.into())
        );
        rig.h.sent(1);
        let (resumes, title) = match joined {
            "receiver" => (b, "Price API"),
            _ => (a, "Dashboards"),
        };
        rig.event(AgentEvent::Session {
            terminal: resumes.terminal,
            session: old.session(),
        });
        let mailbox = &rig.h.r.messages.mailbox;
        let party = mailbox.party_at(resumes.terminal).expect("open");
        assert_eq!(
            (party.id.get(), party.name.as_str()),
            (1, title),
            "{joined}"
        );
        assert_eq!(rig.h.r.needs_you_count(), 1, "{joined}");
        let view = rig.h.r.messages.views.of(a.terminal);
        assert_eq!(view.asking.as_deref(), Some("Price API"), "{joined}");
        let last = feed(&mut rig, 2).pop().expect("a part");
        let other = if joined == "receiver" { 2 } else { 3 };
        let asked = PairView {
            a: 1,
            b: other,
            stopped: false,
            asking: Some(a.terminal.into()),
            without_user: Some(6),
        };
        assert_eq!(last.pairs, [asked], "{joined}");
        let ids: Vec<u64> = last
            .messages
            .iter()
            .flat_map(|m| [m.from.id, m.to.id])
            .collect();
        assert!(ids.contains(&1), "{joined}: {ids:?}");
        assert!(
            ids.iter().all(|id| [1, other].contains(id)),
            "{joined}: {ids:?}"
        );

        // The user's Yes sends the message, from and to the agents as they are now.
        let yes = Duration::from_secs(4);
        let reply = rig.answer(&mut c, "accept", yes, at(5000));
        assert!(
            matches!(reply, ControlReply::Sent { .. }),
            "{joined}: {reply:?}"
        );
        assert_eq!(rig.h.r.needs_you_count(), 0, "{joined}");
        let last = feed(&mut rig, 2).pop().expect("a part");
        assert_eq!(last.pairs, [], "{joined}");
        let sent = last.messages.last().expect("the message");
        let ends = if joined == "receiver" { (2, 1) } else { (1, 3) };
        assert_eq!((sent.from.id, sent.to.id), ends, "{joined}");
        assert_eq!(rig.read(b).len(), 1, "{joined}");
    }
}

/// Which question it is goes with the name: the next one can be about an agent of the same name.
#[test]
fn a_view_says_which_question_is_open() {
    let mut rig = Rig::new();
    let (a, _b, mut first) = asking(&mut rig);
    let c = rig.agent(CLAUDE, 3, "Price API");
    let to = rig
        .h
        .r
        .messages
        .mailbox
        .party_at(c.terminal)
        .expect("open")
        .id;
    let to = format!("a{to}", to = to.get());
    for _ in 0..6 {
        rig.sent(a, &to, at(1000));
        rig.read(c);
    }
    let mut second = rig.message(a, &to, at(1000));
    assert!(matches!(recv(&mut second), ControlReply::Ask { .. }));
    let shown = |rig: &Rig| {
        let view = rig.h.r.messages.views.of(a.terminal);
        (view.asking.is_some(), view.question)
    };
    assert_eq!(shown(&rig), (true, 1), "the oldest");
    rig.answer(&mut first, "accept", Duration::from_secs(4), at(5000));
    assert_eq!(shown(&rig), (true, 2));
    rig.answer(&mut second, "accept", Duration::from_secs(4), at(5000));
    assert_eq!(shown(&rig), (false, 0));
}
