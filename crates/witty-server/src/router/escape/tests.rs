//! A panic past a turn's containment, caught by the router thread's guard: no terminal is dropped (a drop hangs its
//! program up) unless everything ends, and then each is ended once.

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crossbeam_channel::Receiver;
use witty_core::TerminalId;
use witty_protocol::{AttachTo, ClientMsg};
use witty_pty::testing::TerminalScript;

use crate::listener::ListenPlan;
use crate::router::test_support::{self, KeeperCall, RouterHarness};
use crate::router::{Router, RouterEnd, RouterMsg};
use crate::{ServerConfig, TakenOrphans, TerminalKeeper};

/// What a test reads of a router's two terminals once the router is gone.
struct Watch {
    terms: Vec<TerminalId>,
    scripts: Vec<TerminalScript>,
    /// The router's inbox: a terminal whose handle is dropped reports its exit here.
    inbox: Receiver<RouterMsg>,
}

/// A router of `cfg` with one window and two tabs, as its thread would run it, and its [`Watch`].
fn two_tabs(cfg: ServerConfig) -> (Router, Watch) {
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let now = h.r.now;
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let terms: Vec<TerminalId> = h.r.terminals.ids().collect();
    assert_eq!(terms.len(), 2, "two tabs");
    let scripts = terms.iter().map(|t| h.terminal(*t)).collect();
    let inbox = h.r.rx.clone();
    (
        h.into_router(),
        Watch {
            terms,
            scripts,
            inbox,
        },
    )
}

impl Watch {
    /// How many times each terminal was killed, in order.
    fn kills(&self) -> Vec<usize> {
        self.scripts.iter().map(TerminalScript::kills).collect()
    }

    /// How many exits the terminals reported (each a kill or a dropped handle), so far.
    fn exits(&self) -> usize {
        self.inbox
            .try_iter()
            .filter(|m| matches!(m, RouterMsg::TermExited(..)))
            .count()
    }
}

/// Runs `r` as its thread does, the body panicking at once: how it ended, or the text of a panic that escaped the
/// guard. The tests check what was dropped before they check this.
fn run_panicking(r: Router) -> Result<RouterEnd, String> {
    panic::catch_unwind(AssertUnwindSafe(|| {
        r.run_guarded(|_| panic!("injected: a panic past the turn's containment"))
    }))
    .map_err(|p| crate::router::panics::panic_text(&*p).to_owned())
}

/// A panic outside every turn (here, before the loop starts), with a keeper that keeps the terminals: every
/// terminal is left to it, as a turn's unblamed panic leaves them. None is killed, closed in the keeper or dropped,
/// and the router reports `LeftToKeeper`.
#[test]
fn a_panic_outside_a_turn_leaves_every_terminal_to_a_keeping_keeper() {
    let mut cfg = test_support::config();
    let keeper = test_support::keeping_keeper(&mut cfg);
    let (r, t) = two_tabs(cfg);

    let end = run_panicking(r);

    assert_eq!(t.kills(), [0, 0], "a terminal was killed");
    assert_eq!(t.exits(), 0, "a terminal ended: its handle was dropped");
    assert!(
        !keeper
            .all()
            .iter()
            .any(|c| matches!(c, KeeperCall::Close(_))),
        "closed in the keeper: {:?}",
        keeper.all()
    );
    assert_eq!(end, Ok(RouterEnd::LeftToKeeper));
}

/// Without a keeper that keeps the terminals, an escaped panic ends everything as a turn's unblamed panic does: each
/// terminal is closed in the keeper and killed once, and the router reports `Panicked`.
#[test]
fn without_a_keeping_keeper_an_escaped_panic_ends_everything() {
    let mut cfg = test_support::config();
    let keeper = test_support::recording_keeper(&mut cfg);
    let (r, t) = two_tabs(cfg);

    let end = run_panicking(r);

    assert_eq!(t.kills(), [1, 1], "each terminal killed once");
    for id in &t.terms {
        assert_eq!(keeper.closes(*id), 1, "terminal {} closed once", id.get());
    }
    assert_eq!(end, Ok(RouterEnd::Panicked));
}

/// A keeper whose `keeps` panics (or, with `.1`, whose `take_orphans` panics, and which then keeps the terminals),
/// and counts the closes it is asked for.
struct PanickingKeeper(Arc<AtomicUsize>, bool);

impl TerminalKeeper for PanickingKeeper {
    fn register(
        &self,
        _id: TerminalId,
        _pid: u32,
        _fds: (std::os::fd::OwnedFd, std::os::fd::OwnedFd),
    ) {
    }

    fn close(&self, _id: TerminalId) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn take_orphans(&self) -> TakenOrphans {
        assert!(!self.1, "injected: taking the orphans panicked");
        TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }

    fn keeps(&self) -> bool {
        assert!(
            self.1,
            "injected: asking the keeper whether it keeps panicked"
        );
        true
    }
}

#[test]
fn panicking_keeper_contract_still_closes() {
    let k = PanickingKeeper(Arc::default(), true);
    crate::testing::keeper::registration(&k, || None);
    assert_eq!(k.0.load(Ordering::SeqCst), 2);
    crate::testing::keeper::refused_upgrade(&k);
}

#[test]
#[should_panic(expected = "injected: taking the orphans panicked")]
fn panicking_take_violates_the_keeper_contract() {
    crate::testing::keeper::empty_start(&PanickingKeeper(Arc::default(), true), true);
}

#[test]
#[should_panic(expected = "injected: asking the keeper whether it keeps panicked")]
fn panicking_keeps_violates_the_keeper_contract() {
    crate::testing::keeper::empty_start(&PanickingKeeper(Arc::default(), false), true);
}

/// Asking the keeper whether it keeps the terminals panics after a panic: it counts as keeping, so every terminal is
/// left to it, unkilled (the process exits next, which closes the keeper's copies if it does not keep them).
#[test]
fn a_panic_in_keeps_after_a_panic_still_leaves_the_terminals() {
    let mut cfg = test_support::config();
    let closes = Arc::new(AtomicUsize::new(0));
    cfg.keeper = Arc::new(PanickingKeeper(Arc::clone(&closes), false));
    let (mut r, t) = two_tabs(cfg);
    let first: Box<dyn Any + Send> = Box::new("the first panic");

    let went_on = panic::catch_unwind(AssertUnwindSafe(|| r.after_panic(None, &*first)));

    assert!(
        matches!(went_on, Ok(false)),
        "the panic escaped, or the router went on"
    );
    assert_eq!(t.kills(), [0, 0], "a terminal was killed");
    assert_eq!(t.exits(), 0, "a terminal ended: its handle was dropped");
    assert_eq!(closes.load(Ordering::SeqCst), 0, "closed in the keeper");
    assert!(r.left_to_keeper, "not left to the keeper");
    assert!(r.terminals.is_empty(), "the router still holds terminals");
    // The router is forgotten as its thread's guard forgets it: dropping it here would end nothing more, but the
    // test keeps to what the server does.
    std::mem::forget(r);
}

/// A panic that escapes while this server takes over from an older one (here, right after the takeover began): the
/// terminals are the older server's, so none may end. The takeover is given up and nothing is dropped, even with a
/// keeper that does not keep the terminals (which, past the takeover's branch, would end them all).
#[test]
fn an_escaped_panic_while_taking_over_drops_nothing() {
    let mut cfg = test_support::config();
    let keeper = test_support::recording_keeper(&mut cfg);
    let (r, t) = two_tabs(cfg);
    let (_older, ours) = witty_platform::seq_pair().expect("pair");
    let upgrade = crate::Upgrade {
        channel: ours,
        old: std::process::id(),
        bind_own: Box::new(|| Err("injected: no listeners".to_owned())),
        install_integration: Box::new(|| None),
        fail_at: None,
        speaks: witty_protocol::handoff::TAKEOVER_PROTO,
    };
    let plan = ListenPlan {
        router: crossbeam_channel::unbounded().0,
        epoch: Instant::now(),
        budget: crate::QueueBudget::default(),
        latency: Arc::new(crate::latency::KeyStamps::new(false)),
        shutdown: witty_platform::shutdown_listener,
        handshake: crate::HANDSHAKE_TIMEOUT,
    };

    let end = panic::catch_unwind(AssertUnwindSafe(|| {
        r.run_guarded(|r| {
            r.begin_incoming(upgrade, plan);
            assert!(r.takeover.is_incoming(), "the takeover began");
            panic!("injected: a panic past the turn's containment while taking over")
        })
    }))
    .map_err(|p| crate::router::panics::panic_text(&*p).to_owned());

    assert_eq!(t.kills(), [0, 0], "a terminal was killed");
    assert_eq!(t.exits(), 0, "a terminal ended: its handle was dropped");
    assert!(
        !keeper
            .all()
            .iter()
            .any(|c| matches!(c, KeeperCall::Close(_))),
        "closed in the keeper: {:?}",
        keeper.all()
    );
    assert_eq!(end, Ok(RouterEnd::Aborted));
}

/// `Router::run` runs its start-up steps under the router thread's guard: taking the orphans panics (a step outside
/// every turn), with a keeper that keeps the terminals, and every terminal is left to it. None is killed, closed in
/// the keeper or dropped, and the router reports `LeftToKeeper`.
#[test]
fn a_panic_in_run_s_start_up_leaves_every_terminal_to_a_keeping_keeper() {
    let mut cfg = test_support::config();
    let closes = Arc::new(AtomicUsize::new(0));
    cfg.keeper = Arc::new(PanickingKeeper(Arc::clone(&closes), true));
    let (r, t) = two_tabs(cfg);
    let dir = tempfile::tempdir().expect("dir");
    let listening = crate::listener::Listening::start(
        witty_platform::listen_at(&dir.path().join("s.sock")).expect("listen"),
        crossbeam_channel::unbounded().0,
        Instant::now(),
        crate::QueueBudget::default(),
        Arc::new(crate::latency::KeyStamps::new(false)),
        witty_platform::shutdown_listener,
        crate::HANDSHAKE_TIMEOUT,
    )
    .expect("listening");

    let end = panic::catch_unwind(AssertUnwindSafe(|| r.run(listening)))
        .map_err(|p| crate::router::panics::panic_text(&*p).to_owned());

    assert_eq!(t.kills(), [0, 0], "a terminal was killed");
    assert_eq!(t.exits(), 0, "a terminal ended: its handle was dropped");
    assert_eq!(closes.load(Ordering::SeqCst), 0, "closed in the keeper");
    assert_eq!(end, Ok(RouterEnd::LeftToKeeper));
}
