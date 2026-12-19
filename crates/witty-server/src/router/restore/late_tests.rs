//! Orphans the keeper hands over after the take at start, seen from the router: which it takes over, which it closes
//! in the keeper and which it only drops.

use std::sync::Arc;

use crossbeam_channel::{Sender, unbounded};
use witty_core::{LATE_ID_ROOM, TerminalId, WindowId};
use witty_protocol::{AttachTo, ClientMsg};

use super::tests::panicking_config;
use crate::router::test_support::{
    KeeperCalls, LIVENESS, RouterHarness, capture_logs, config, late, orphan_keeper,
    orphan_keeper_not_whole,
};
use crate::router::{RouterEnd, RouterMsg, Turn, Wake};

/// A harness whose keeper keeps the terminals and hands over no orphan at start, with window 1 attached: its
/// terminal, and what the keeper is asked.
fn one_window() -> (RouterHarness, TerminalId, KeeperCalls) {
    let mut cfg = config();
    let calls = orphan_keeper(&mut cfg, &[]);
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    (h, t, calls)
}

/// The keeper hands over late a terminal this server already holds, the same program: it was handed over twice.
/// Only the copies are dropped: nothing is closed in the keeper, and the terminal held runs on.
#[test]
fn a_late_orphan_held_here_with_the_same_program_is_only_dropped() {
    let (mut h, t, calls) = one_window();
    let pid = h.r.terminals.get(t).expect("held").shell_pid();
    let (orphan, _exit) = late(t, pid);

    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);

    assert_eq!(calls.closes(t), 0, "closed: {:?}", calls.all());
    assert_eq!(h.terminal(t).kills(), 0, "the held terminal was killed");
    assert!(h.r.terminals.get(t).is_some(), "no longer held");
    assert!(h.r.model.terminal(t).is_some(), "gone from the model");
}

/// A late orphan whose id a terminal of this server has, another program, is closed in the keeper; the
/// terminal held here is not killed.
#[test]
fn a_late_orphan_whose_id_another_program_holds_is_closed() {
    let (mut h, t, calls) = one_window();
    let pid = h.r.terminals.get(t).expect("held").shell_pid();
    let (orphan, _exit) = late(t, pid + 1);

    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);

    assert_eq!(calls.closes(t), 1, "{:?}", calls.all());
    assert_eq!(h.terminal(t).kills(), 0, "the held terminal was killed");
    assert!(h.r.terminals.get(t).is_some(), "no longer held");
}

/// A late orphan while everything ends is closed in the keeper, not taken over.
#[test]
fn a_late_orphan_while_everything_ends_is_closed() {
    let (mut h, _t, calls) = one_window();
    h.r.ending = true;
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);

    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);

    assert_eq!(calls.closes(nine), 1, "{:?}", calls.all());
    assert!(h.r.terminals.get(nine).is_none(), "taken over");
    assert!(h.r.model.terminal(nine).is_none(), "in the model");
}

/// A late orphan while this server takes over from an older one: only its copies are dropped, and the keeper keeps
/// it (the upgrade's take hands it on). Nothing is closed and nothing taken over.
#[test]
fn a_late_orphan_during_an_upgrade_is_left_with_the_keeper() {
    let (mut h, _t, calls) = one_window();
    // The older server's end stays open and silent: the takeover waits on it.
    let (_older, ours) = witty_platform::seq_pair().expect("pair");
    let upgrade = crate::Upgrade {
        channel: ours,
        old: std::process::id(),
        bind_own: Box::new(|| Err("injected: no listeners".to_owned())),
        install_integration: Box::new(|| None),
        fail_at: None,
        speaks: witty_protocol::handoff::TAKEOVER_PROTO,
    };
    let plan = crate::listener::ListenPlan {
        router: unbounded().0,
        epoch: std::time::Instant::now(),
        budget: crate::QueueBudget::default(),
        latency: Arc::new(crate::latency::KeyStamps::new(false)),
        shutdown: witty_platform::shutdown_listener,
        handshake: crate::HANDSHAKE_TIMEOUT,
    };
    h.r.begin_incoming(upgrade, plan);
    assert!(h.r.takeover.is_active(), "the upgrade runs");
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);

    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);

    assert!(h.r.takeover.is_active(), "the upgrade still runs");
    assert_eq!(calls.closes(nine), 0, "{:?}", calls.all());
    assert!(h.r.terminals.get(nine).is_none(), "taken over");
    assert!(h.r.model.terminal(nine).is_none(), "in the model");
}

/// A late orphan with a free id is taken over into "Recovered", held by the router; nothing is closed.
#[test]
fn a_late_orphan_is_taken_over_into_recovered() {
    let (mut h, _t, calls) = one_window();
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);

    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);

    assert_eq!(calls.closes(nine), 0, "{:?}", calls.all());
    assert!(h.r.terminals.get(nine).is_some(), "not held");
    let recovered: Vec<Vec<TerminalId>> =
        h.r.model
            .workspaces()
            .find(|w| w.name == "Recovered")
            .expect("a Recovered workspace")
            .tabs
            .iter()
            .map(witty_core::Tab::terminals)
            .collect();
    assert_eq!(recovered, vec![vec![nine]]);
}

/// Nothing was saved and no orphan came by the wait, but the keeper's list was not whole: the window's fresh terminal
/// takes none of the first ids, so the orphan that then comes under one of them is taken over, not closed (#604).
#[test]
fn a_late_orphan_is_taken_though_nothing_was_saved() {
    let mut cfg = config();
    let calls = orphan_keeper_not_whole(&mut cfg, &[]);
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let fresh = h.r.connections.terms_of(WindowId::from(1))[0];
    assert!(fresh.get() > LATE_ID_ROOM, "{fresh:?}");
    let two = TerminalId::from(2);
    let (orphan, _exit) = late(two, 4002);

    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);

    assert_eq!(calls.closes(two), 0, "{:?}", calls.all());
    assert!(h.r.terminals.get(two).is_some(), "not held");
    assert!(h.r.model.terminal(two).is_some(), "not in the model");
}

/// A start whose list was not whole restores even with nothing saved, to leave ids free; the log says layouts were
/// restored only when something was.
#[test]
fn a_restore_of_nothing_is_not_logged_as_one() {
    let restored = |orphans: &[u64]| {
        let mut cfg = config();
        let _calls = orphan_keeper_not_whole(&mut cfg, orphans);
        let mut h = RouterHarness::new(cfg);
        h.r.take_orphans();
        let log = capture_logs(|| h.r.restore_layouts());
        log.contains("restored the saved workspace layouts")
    };
    assert!(!restored(&[]), "logged though nothing was restored");
    assert!(
        restored(&[5]),
        "not logged though a terminal was taken over"
    );
}

/// A restore that panics after a take that was not whole: the model rebuilt leaves the ids of late orphans free as the
/// one it replaces did.
#[test]
fn a_restore_that_panics_keeps_the_room() {
    let mut cfg = panicking_config();
    let calls = orphan_keeper_not_whole(&mut cfg, &[5, 9]);
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let mut before: Vec<TerminalId> = h.r.terminals.ids().collect();
    before.sort();
    assert_eq!(before, [5, 9].map(TerminalId::from), "taken over");

    let now = h.r.now;
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);

    let fresh =
        h.r.terminals
            .ids()
            .find(|t| !before.contains(t))
            .expect("the new tab's terminal");
    assert!(fresh.get() > 9 + LATE_ID_ROOM, "{fresh:?}");
    let ten = TerminalId::from(10);
    let (orphan, _exit) = late(ten, 4010);
    h.msg(RouterMsg::LateOrphan(orphan), now);
    assert_eq!(calls.closes(ten), 0, "{:?}", calls.all());
    assert!(h.r.terminals.get(ten).is_some(), "not held");
}

/// A late orphan still in the inbox when the router decides to exit (here after Quit All) is closed in the keeper
/// by the exit, as one handled while everything ends is: nothing reads the inbox after the exit decision.
#[test]
fn a_late_orphan_waiting_in_the_inbox_at_the_exit_is_closed() {
    let mut cfg = config();
    let calls = orphan_keeper(&mut cfg, &[]);
    let inbox = cfg.inbox.sender();
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);
    inbox
        .send(RouterMsg::LateOrphan(orphan))
        .expect("the orphan queued");

    let mut poll = std::time::Instant::now() + LIVENESS;
    let quit = Wake::Msg(RouterMsg::FromClient(WindowId::from(1), ClientMsg::QuitAll));
    let now = h.r.now;
    let turn = h.r.turn(quit, now, &mut None, &mut poll);
    assert!(matches!(turn, Turn::Exit), "Quit All did not exit");
    let end = h.into_router().conclude(RouterEnd::Clean);

    assert_eq!(calls.closes(nine), 1, "{:?}", calls.all());
    assert_eq!(end, RouterEnd::Clean);
}

/// The late orphan a [`LateAtClose`] puts in the router's inbox, once armed.
type Armed = Arc<parking_lot::Mutex<Option<(Sender<RouterMsg>, crate::Orphan)>>>;

/// A keeper that keeps the terminals and records what it is asked to close; once armed, its next close puts a late
/// orphan in the router's inbox, as the keeper link's reader hands one over while the exit runs.
#[derive(Default)]
struct LateAtClose {
    closes: Arc<parking_lot::Mutex<Vec<TerminalId>>>,
    armed: Armed,
}

impl crate::TerminalKeeper for LateAtClose {
    fn register(
        &self,
        _id: TerminalId,
        _pid: u32,
        _fds: (std::os::fd::OwnedFd, std::os::fd::OwnedFd),
    ) {
    }

    fn close(&self, id: TerminalId) {
        self.closes.lock().push(id);
        if let Some((inbox, orphan)) = self.armed.lock().take() {
            inbox
                .send(RouterMsg::LateOrphan(orphan))
                .expect("the orphan queued");
        }
    }

    fn take_orphans(&self) -> crate::TakenOrphans {
        crate::TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }

    fn keeps(&self) -> bool {
        true
    }
}

#[test]
fn late_at_close_keeper_contract() {
    use crate::testing::keeper;

    let k = LateAtClose::default();
    keeper::empty_start(&k, true);
    keeper::registration(&k, || None);
    assert_eq!(*k.closes.lock(), [TerminalId::from(2), TerminalId::from(3)]);
    keeper::refused_upgrade(&k);
}

/// A late orphan that comes while the exit's last steps run (here as its terminal is killed, after the inbox was
/// read for the welcomed windows) is closed in the keeper before the exit returns.
#[test]
fn a_late_orphan_that_comes_during_the_exit_is_closed() {
    let mut cfg = config();
    let keeper = LateAtClose::default();
    let (closes, armed) = (Arc::clone(&keeper.closes), Arc::clone(&keeper.armed));
    cfg.keeper = Arc::new(keeper);
    let inbox = cfg.inbox.sender();
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);
    *armed.lock() = Some((inbox, orphan));

    // The loop ended with the terminal still held: the exit kills it, which closes it in the keeper.
    let end = h.into_router().conclude(RouterEnd::Clean);

    assert_eq!(*closes.lock(), [t, nine], "closed in the keeper");
    assert_eq!(end, RouterEnd::Clean);
}
