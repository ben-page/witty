//! The panic classifier's blame tests: which message blames which terminal.

use std::any::Any;
use std::sync::Arc;

use witty_core::{ContextFolder, TerminalContext, TerminalId, WindowId};
use witty_protocol::{AttachTo, TabId, TerminalId as WireId};

use super::*;
use crate::router::test_support;

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn context_answer(key: ContextKey) -> RouterMsg {
    RouterMsg::Context(ContextAnswer {
        key,
        folder: ContextFolder::as_given("/w".to_owned()),
        ctx: TerminalContext::default(),
    })
}

#[test]
fn a_terminals_own_messages_blame_it_and_drop_once_it_stops() {
    for (i, msg) in [
        RouterMsg::TermEvents(t(3)),
        context_answer(ContextKey::Terminal(t(3))),
        RouterMsg::Agent(AgentEvent::Ended { terminal: t(3) }),
    ]
    .into_iter()
    .enumerate()
    {
        let b = blamed(&msg).unwrap_or_else(|| panic!("message {i} names a terminal"));
        assert_eq!((b.term, b.event), (t(3), true), "message {i}");
    }
}

#[test]
fn a_command_blames_its_term_but_is_never_dropped() {
    let msg = RouterMsg::FromClient(
        WindowId::from(1),
        ClientMsg::Resize {
            term: WireId::from(4),
            cols: 80,
            rows: 24,
            cell_px: None,
        },
    );
    let b = blamed(&msg).unwrap_or_else(|| panic!("a resize names a terminal"));
    assert_eq!((b.term, b.event), (t(4), false));
}

#[test]
fn exits_new_tabs_and_probes_blame_nobody() {
    for (i, msg) in [
        RouterMsg::TermExited(t(3), Some(0)),
        context_answer(ContextKey::Probe(1)),
        RouterMsg::FromClient(
            WindowId::from(1),
            ClientMsg::NewTab {
                cwd_from: Some(WireId::from(3)),
            },
        ),
        RouterMsg::FromClient(
            WindowId::from(1),
            ClientMsg::CloseUnlessRunning(CloseTarget::Tabs([TabId::from(3)].into())),
        ),
        RouterMsg::Agent(AgentEvent::Notice("x".to_owned())),
        RouterMsg::ClientGone(WindowId::from(1)),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(blamed(&msg).is_none(), "message {i}");
    }
}

#[test]
fn a_command_that_adds_a_terminal_blames_nobody() {
    let w = WindowId::from(1);
    for (i, msg) in [
        ClientMsg::Split {
            term: WireId::from(3),
            dir: witty_protocol::SplitDir::Right,
        },
        ClientMsg::MoveTerminalToWorkspace {
            term: WireId::from(3),
            to: witty_protocol::WorkspaceTarget::New,
        },
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            blamed(&RouterMsg::FromClient(w, msg)).is_none(),
            "message {i}"
        );
    }
}

/// A held command's answer and a link request name their terminal, and their
/// handlers check the window's reach (`owned`, `guarded`): a panic in either
/// stops only that terminal.
#[test]
fn answer_held_and_link_at_blame_their_terminal() {
    let w = WindowId::from(1);
    for (i, msg) in [
        ClientMsg::AnswerHeld {
            term: WireId::from(4),
            run: true,
        },
        ClientMsg::LinkAt {
            term: WireId::from(4),
            request: 7,
            at: witty_protocol::Pos::default(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let b = blamed(&RouterMsg::FromClient(w, msg))
            .unwrap_or_else(|| panic!("message {i} names a terminal"));
        assert_eq!(
            (b.term, b.event, b.window),
            (t(4), false, Some(w)),
            "message {i}"
        );
    }
}

/// A panic in a command from a window that cannot reach the named
/// terminal is the window's, not the terminal's: everything ends. The
/// window that shows it blames and stops it.
#[test]
fn a_command_is_blamed_on_a_terminal_only_if_its_window_can_reach_it() {
    let msg = |w: u64, term: TerminalId| {
        RouterMsg::FromClient(
            WindowId::from(w),
            ClientMsg::Resize {
                term: WireId::from(term.get()),
                cols: 80,
                rows: 24,
                cell_px: None,
            },
        )
    };
    let panicked: Box<dyn Any + Send> = Box::new("handler");
    let setup = || {
        let spawner = Arc::new(test_support::CwdPanicSpawner::default());
        let mut r = test_support::router_with(spawner);
        let (la, ga) = test_support::link(WindowId::from(1), AttachTo::Default);
        let (lb, gb) = test_support::link(
            WindowId::from(2),
            AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
        );
        r.attach(la);
        r.attach(lb);
        let term = r
            .connections
            .terms_of(WindowId::from(2))
            .first()
            .copied()
            .expect("window 2's terminal");
        (r, term, ga, gb)
    };

    let (mut r, term, _ga, _gb) = setup();
    let blame = blamed(&msg(1, term));
    assert!(!r.contain(blame, &*panicked), "window 1 cannot reach it");
    assert!(!r.terminals.is_stopped(term), "its terminal is not stopped");

    let (mut r, term, _ga, _gb) = setup();
    let blame = blamed(&msg(2, term));
    assert!(r.contain(blame, &*panicked), "window 2 shows it");
    assert!(r.terminals.is_stopped(term), "its terminal is stopped");

    // A held command's answer from a window that cannot reach the terminal
    // (another window's workspace) is refused by the same reach rule.
    let (mut r, term, _ga, _gb) = setup();
    let answer = RouterMsg::FromClient(
        WindowId::from(1),
        ClientMsg::AnswerHeld {
            term: WireId::from(term.get()),
            run: true,
        },
    );
    assert!(
        !r.contain(blamed(&answer), &*panicked),
        "window 1 cannot reach it"
    );
    assert!(!r.terminals.is_stopped(term), "its terminal is not stopped");

    // So is a link request from that window.
    let (mut r, term, _ga, _gb) = setup();
    let link = RouterMsg::FromClient(
        WindowId::from(1),
        ClientMsg::LinkAt {
            term: WireId::from(term.get()),
            request: 7,
            at: witty_protocol::Pos::default(),
        },
    );
    assert!(
        !r.contain(blamed(&link), &*panicked),
        "window 1 cannot reach it"
    );
    assert!(!r.terminals.is_stopped(term), "its terminal is not stopped");
}

/// A command that names a terminal in any workspace by design (a row's
/// close) keeps its blame whichever window sends it, and a window that
/// only previews a terminal reaches it.
#[test]
fn cross_window_commands_and_previews_keep_their_blame() {
    let spawner = Arc::new(test_support::CwdPanicSpawner::default());
    let mut r = test_support::router_with(spawner);
    let (la, _ga) = test_support::link(WindowId::from(1), AttachTo::Default);
    let (lb, _gb) = test_support::link(
        WindowId::from(2),
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    r.attach(la);
    r.attach(lb);
    let term = r
        .connections
        .terms_of(WindowId::from(2))
        .first()
        .copied()
        .expect("window 2's terminal");
    let panicked: Box<dyn Any + Send> = Box::new("handler");
    let from_1 = |m| RouterMsg::FromClient(WindowId::from(1), m);

    let id = WireId::from(term.get());
    let target = CloseTarget::Terminal(id);
    for close in [
        ClientMsg::CloseTerminal { term: id },
        ClientMsg::CloseUnlessRunning(target),
    ] {
        r.terminals.stopped_mut().clear();
        let blame = blamed(&from_1(close));
        assert!(r.contain(blame, &*panicked), "a row close names it by id");
        assert!(r.terminals.is_stopped(term));
    }

    let paste = || {
        from_1(ClientMsg::Paste {
            term: WireId::from(term.get()),
            text: witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
        })
    };
    r.terminals.stopped_mut().clear();
    assert!(!r.contain(blamed(&paste()), &*panicked), "not shown to 1");
    r.connections.set_preview(WindowId::from(1), Some(term));
    assert!(r.contain(blamed(&paste()), &*panicked), "1 previews it");
    assert!(r.terminals.is_stopped(term));
}
