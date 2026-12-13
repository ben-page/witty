use jetty_core::TerminalId;
use jetty_protocol::{AttachTo, ClientMsg, OlderTerminalView, ServerMsg, WireText};

use super::super::test_support::{self, KeeperCall, KeeperCalls, RouterHarness};
use super::super::{Moment, RouterMsg};
use crate::OlderTerminal;

/// An older build's terminal, as the keeper reports it: server 900's terminal `terminal`, program `pid`.
fn older(terminal: u64, pid: u32, command: &str) -> OlderTerminal {
    OlderTerminal {
        server: 900,
        terminal: TerminalId::from(terminal),
        pid,
        command: command.to_owned(),
    }
}

/// The `older` list of the last Overview window `w` was sent since the last look; `None` when none was sent.
fn last_older(h: &mut RouterHarness, w: u64) -> Option<Vec<OlderTerminalView>> {
    h.sent(w).into_iter().rev().find_map(|m| match m {
        ServerMsg::Overview(v) => Some(v.older.into_vec()),
        _ => None,
    })
}

fn view(pid: u32, command: &str) -> OlderTerminalView {
    OlderTerminalView {
        pid,
        command: WireText::cut(command),
    }
}

/// A window with a workspace, subscribed to the Overview, and an empty window (the Overview only), under a recording
/// keeper; the keeper's record taken so far.
fn two_overviews() -> (RouterHarness, KeeperCalls, Moment) {
    let mut cfg = test_support::config();
    let keeper = test_support::recording_keeper(&mut cfg);
    let mut h = RouterHarness::new(cfg);
    let now = h.r.now;
    h.attach(1, AttachTo::Default);
    h.from(1, ClientMsg::SubscribeOverview { on: true }, now);
    h.attach(2, AttachTo::Overview);
    (h, keeper, now)
}

/// Every window that starts receiving the Overview has the keeper asked for the older build's terminals; the answer
/// is listed in the Overview of each. Ending one, from either kind of window, asks the keeper to end it (the server
/// and terminal the keeper named, not the pid the window gave) and to list again; it leaves the list at once. A pid
/// not listed asks nothing.
#[test]
fn end_older_terminal_asks_the_keeper() {
    let (mut h, keeper, now) = two_overviews();
    let asked = |k: &KeeperCalls| {
        k.all()
            .iter()
            .filter(|c| **c == KeeperCall::ListOlder)
            .count()
    };
    assert_eq!(asked(&keeper), 2, "{:?}", keeper.all());

    h.msg(
        RouterMsg::OlderTerminals(vec![older(7, 4321, "vim a"), older(8, 4322, "top")]),
        now,
    );
    let both = vec![view(4321, "vim a"), view(4322, "top")];
    assert_eq!(last_older(&mut h, 1), Some(both.clone()));
    assert_eq!(last_older(&mut h, 2), Some(both));

    let before = keeper.all().len();
    h.from(2, ClientMsg::EndOlderTerminal { pid: 4321 }, now);
    assert_eq!(
        keeper.all()[before..],
        [
            KeeperCall::EndOlder(900, TerminalId::from(7)),
            KeeperCall::ListOlder
        ]
    );
    assert_eq!(last_older(&mut h, 1), Some(vec![view(4322, "top")]));
    assert_eq!(last_older(&mut h, 2), Some(vec![view(4322, "top")]));

    let before = keeper.all().len();
    h.from(1, ClientMsg::EndOlderTerminal { pid: 4322 }, now);
    assert_eq!(
        keeper.all()[before..],
        [
            KeeperCall::EndOlder(900, TerminalId::from(8)),
            KeeperCall::ListOlder
        ]
    );
    assert_eq!(last_older(&mut h, 1), Some(Vec::new()));

    let before = keeper.all().len();
    h.from(1, ClientMsg::EndOlderTerminal { pid: 4321 }, now);
    h.from(2, ClientMsg::EndOlderTerminal { pid: 1 }, now);
    assert_eq!(keeper.all().len(), before, "{:?}", keeper.all());
}

/// The keeper's same answer again changes nothing the Overview shows, so it publishes nothing.
#[test]
fn the_same_older_list_again_publishes_nothing() {
    let (mut h, _keeper, now) = two_overviews();
    h.msg(
        RouterMsg::OlderTerminals(vec![older(7, 4321, "vim a")]),
        now,
    );
    assert!(last_older(&mut h, 2).is_some());
    h.msg(
        RouterMsg::OlderTerminals(vec![older(7, 4321, "vim a")]),
        now,
    );
    assert_eq!(last_older(&mut h, 2), None);
}
