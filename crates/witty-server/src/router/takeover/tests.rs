//! The upgrade's decisions that need no new server: what a window relaunches as, and what is dropped meanwhile.

use crossbeam_channel::Receiver;
use witty_protocol::{ClientMsg, TerminalId};

use super::old::{exe_of, survivor};
use super::*;
use crate::router::test_support::RouterHarness;

mod abort;
mod keeper_lost;
mod late_orphans;

/// Puts `h` in handoff 1, begun at 0 and bounded at `deadline` ms, with no terminal paused and no takeover thread: the
/// test reports for it ([`reports`]), and asked for `Released` it has said it already. The new server's end of the
/// channel: kept, it stays open and silent.
fn begin_handoff(h: &mut RouterHarness, deadline: u64) -> SeqStream {
    begin_handoff_asking(h, deadline).0
}

/// The same, and what the takeover thread would hear: that it may send `Released`.
fn begin_handoff_asking(h: &mut RouterHarness, deadline: u64) -> (SeqStream, Receiver<()>) {
    let (ours, theirs) = witty_platform::seq_pair().expect("a channel");
    let (release, asked) = crossbeam_channel::bounded(1);
    let (said, released) = crossbeam_channel::bounded(1);
    said.send(true).expect("room for one");
    h.r.takeover.last_id = 1;
    h.r.takeover.current = Some(Handoff {
        id: 1,
        exe: WirePath::new("/opt/witty/witty".to_owned()).expect("within the cap"),
        channel: Arc::new(ours),
        deadline: RouterHarness::at(deadline).at,
        paused: Vec::new(),
        thread: peer::Thread { release, released },
    });
    h.r.takeover.state = TakeoverState::Paused;
    (theirs, asked)
}

impl RouterHarness {
    /// Simulate a handoff. Keep the peer open until [`Self::fail_handoff`].
    pub(in crate::router) fn handoff(&mut self) -> SeqStream {
        begin_handoff(self, 3_600_000)
    }

    /// The same, and what tells the takeover thread to send `Released`.
    pub(in crate::router) fn handoff_asking(&mut self) -> (SeqStream, Receiver<()>) {
        begin_handoff_asking(self, 3_600_000)
    }

    /// The new server is ready: this one hands over, and ends with this turn.
    pub(in crate::router) fn finish_handoff(&mut self) {
        let kept_layout = true;
        self.msg(reports(PeerEvent::Ready { kept_layout }), self.r.now);
        assert!(self.r.takeover.handed_over());
    }

    /// Listen on a socket in the folder returned, as a server that can hand itself over does.
    pub(in crate::router) fn listen(&mut self) -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("a folder");
        let listener =
            witty_platform::listen_at(&folder.path().join("server.sock")).expect("a socket");
        let plan = crate::listener::ListenPlan {
            router: crossbeam_channel::unbounded().0,
            epoch: std::time::Instant::now(),
            budget: crate::QueueBudget::default(),
            latency: Arc::new(crate::latency::KeyStamps::new(false)),
            shutdown: witty_platform::shutdown_listener,
            handshake: crate::HANDSHAKE_TIMEOUT,
        };
        self.r.listening = Some(plan.start(listener).expect("listening"));
        folder
    }

    /// Fail the handoff, including replay of the commands it held.
    pub(in crate::router) fn fail_handoff(&mut self) {
        self.msg(reports(PeerEvent::Failed("no answer".into())), self.r.now);
    }
}

/// The takeover thread of [`begin_handoff`]'s handoff reports `event`.
fn reports(event: PeerEvent) -> RouterMsg {
    RouterMsg::Takeover(TakeoverMsg::Peer { id: 1, event })
}

#[test]
fn the_new_client_must_be_a_utf8_path_the_wire_carries() {
    assert_eq!(
        exe_of(b"/opt/witty/witty".to_vec()).map(WirePath::into_string),
        Ok("/opt/witty/witty".to_owned())
    );
    assert!(exe_of(Vec::new()).is_err(), "empty");
    assert!(exe_of(vec![0xff, 0xfe]).is_err(), "not UTF-8");
    assert!(
        exe_of(vec![b'a'; witty_protocol::MAX_ARG + 1]).is_err(),
        "over the cap"
    );
}

/// While a handoff runs every command but `Detach` is held; a `Sync` waits only behind its own window's held commands,
/// and a window that leaves takes them with it.
#[test]
fn sync_waits_behind_held_commands_and_detach_passes() {
    use witty_core::WindowId;

    let (tx, _rx) = crossbeam_channel::unbounded();
    let mut t = Takeover::new(tx, None, None, None);
    let (w, other) = (WindowId::from(1), WindowId::from(2));
    let text = ClientMsg::Text {
        term: TerminalId(1),
        text: witty_protocol::WireText::cut("x"),
    };
    let sync = ClientMsg::Sync { id: 1 };
    assert!(!t.holds(w, &text), "idle: nothing is held");
    for state in [TakeoverState::Paused, TakeoverState::AwaitingReady] {
        t.state = state;
        assert!(t.holds(w, &text), "{state:?}");
        assert!(
            t.holds(w, &ClientMsg::NewTab { cwd_from: None }),
            "{state:?}"
        );
        assert!(
            !t.holds(w, &sync),
            "{state:?}: nothing held, answered at once"
        );
        assert!(!t.holds(w, &ClientMsg::Detach), "{state:?}");
        t.hold(w, text.clone());
        assert!(t.holds(w, &sync), "{state:?}: behind the text");
        assert!(!t.holds(other, &sync), "{state:?}: another window's");
        assert!(!t.holds(w, &ClientMsg::Detach), "{state:?}");
        t.forget_window(w);
        assert!(!t.holds(w, &sync), "{state:?}: the window left");
    }
}

/// A window's held text stops at `MAX_PASTE` bytes, and with it everything it sends later; another window holds on.
#[test]
fn held_text_past_max_paste_drops_the_rest_of_that_window() {
    use witty_core::WindowId;
    use witty_protocol::{MAX_PASTE, WireText};

    let (tx, _rx) = crossbeam_channel::unbounded();
    let mut t = Takeover::new(tx, None, None, None);
    t.state = TakeoverState::Paused;
    let (w, other) = (WindowId::from(1), WindowId::from(2));
    let paste = |s: String| ClientMsg::Paste {
        term: TerminalId(1),
        text: WireText::try_new(s).expect("within the cap"),
    };
    let text = |s: &str| ClientMsg::Text {
        term: TerminalId(1),
        text: WireText::cut(s),
    };
    t.hold(w, paste("p".repeat(MAX_PASTE - 1)));
    t.hold(w, text("ab"));
    t.hold(w, ClientMsg::NewTab { cwd_from: None });
    t.hold(other, text("c"));
    let held: Vec<_> = t.held.take().commands.into_iter().collect();
    assert_eq!(held.len(), 2, "the paste and the other window's text");
    assert_eq!(held[0].0, w);
    assert_eq!(held[1], (other, text("c")));
}

/// The last guard: while a handoff runs, a terminal no command started (a tab placed late, a workspace kept open)
/// is refused as a failed spawn, so nothing runs that the new server would not take over.
#[test]
fn no_terminal_starts_while_a_handoff_runs() {
    use witty_core::WindowId;
    use witty_protocol::AttachTo;

    use crate::router::test_support::{self, link};

    let spawner = witty_pty::testing::ScriptedSpawner::new();
    let mut cfg = test_support::config();
    cfg.spawner = spawner.clone();
    let mut r = test_support::router_of(cfg);
    let w = WindowId::from(1);
    let (l, _guard) = link(w, AttachTo::Default);
    r.attach(l);
    assert_eq!(spawner.specs().len(), 1, "the window's first terminal");
    let ws = r.connections.workspace_of(w).expect("a workspace");
    r.takeover.state = TakeoverState::Paused;
    let fx = r.model.new_tab(ws, None);
    r.apply(fx);
    assert_eq!(
        spawner.specs().len(),
        1,
        "a terminal started during the handoff"
    );
    assert_eq!(
        r.model.workspace(ws).map(|wk| wk.tabs.len()),
        Some(1),
        "the refused tab stays"
    );
}

/// A re-run that comes due while a handoff runs waits for its end: typed during the handoff it could still wait in
/// the writer when the old server exits, and be cut off. After an abort it is typed, once.
#[test]
fn a_rerun_is_not_typed_while_a_handoff_runs() {
    use witty_core::{SessionId, SessionRecord, SessionStore, StoreError, UnixSeconds, WindowId};
    use witty_protocol::AttachTo;

    use crate::router::test_support::config;

    const LAST: &str = "echo RERUN-42";
    struct Preloaded;
    impl SessionStore for Preloaded {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(vec![SessionRecord {
                id: SessionId::from(1),
                cwd: None,
                title: "bash".into(),
                closed_at_unix: UnixSeconds(1),
                last_command: Some(LAST.to_owned()),
                agent: None,
                profile: None,
            }])
        }
        fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
            Ok(())
        }
    }

    let mut cfg = config();
    cfg.store = Box::new(Preloaded);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let before = h.r.connections.terms_of(WindowId::from(1)).clone();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: SessionId::from(1).into(),
            rerun: true,
            launch: None,
        },
        RouterHarness::at(0),
    );
    let t =
        *h.r.connections
            .terms_of(WindowId::from(1))
            .iter()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    let shell = h.terminal(t);
    // The prompt, with no bracketed paste: the re-run waits `editor_fallback` for the line editor.
    shell.output(b"\x1b]133;A\x07$ ");
    h.tick(RouterHarness::at(1));
    assert!(shell.take_written().is_empty(), "typed before its time");

    h.r.takeover.state = TakeoverState::Paused;
    let i = h.r.intervals;
    let past = u64::try_from((i.editor_fallback + i.editor_poll).as_millis()).expect("in range");
    h.tick(RouterHarness::at(1 + past));
    h.tick(RouterHarness::at(1 + 2 * past));
    assert!(
        shell.take_written().is_empty(),
        "typed while the handoff ran"
    );

    h.r.takeover.state = TakeoverState::Idle;
    h.tick(RouterHarness::at(1 + 3 * past));
    let typed = String::from_utf8(shell.take_written()).expect("UTF-8");
    assert_eq!(typed.matches(LAST).count(), 1, "{typed:?}");
}

/// A re-run that is due while a handoff runs does not make the router wake at once and spin until the handoff ends:
/// the router waits for its next real deadline. After an abort the re-run is due again.
#[test]
fn a_due_rerun_does_not_pull_the_wake_into_the_past_while_a_handoff_runs() {
    use witty_core::{SessionId, SessionRecord, SessionStore, StoreError, UnixSeconds, WindowId};
    use witty_protocol::AttachTo;

    use crate::router::test_support::config;

    const LAST: &str = "echo RERUN-42";
    struct Preloaded;
    impl SessionStore for Preloaded {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(vec![SessionRecord {
                id: SessionId::from(1),
                cwd: None,
                title: "bash".into(),
                closed_at_unix: UnixSeconds(1),
                last_command: Some(LAST.to_owned()),
                agent: None,
                profile: None,
            }])
        }
        fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
            Ok(())
        }
    }

    let mut cfg = config();
    cfg.store = Box::new(Preloaded);
    // Due before the layout save the reopen leaves pending.
    cfg.intervals.editor_fallback = std::time::Duration::from_millis(150);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let before = h.r.connections.terms_of(WindowId::from(1)).clone();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: SessionId::from(1).into(),
            rerun: true,
            launch: None,
        },
        RouterHarness::at(0),
    );
    let t =
        *h.r.connections
            .terms_of(WindowId::from(1))
            .iter()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    let shell = h.terminal(t);
    // The prompt, with no bracketed paste: the re-run waits `editor_fallback` for the line editor.
    shell.output(b"\x1b]133;A\x07$ ");
    h.tick(RouterHarness::at(1));
    assert!(shell.take_written().is_empty(), "typed before its time");

    let far_poll = h.next_poll;
    let due = RouterHarness::at(1 + ms(h.r.intervals.editor_fallback) + 1);
    h.r.now = due;
    assert!(h.r.next_wake(far_poll) <= due.at, "the re-run is due");

    h.r.takeover.state = TakeoverState::Paused;
    // The reopen left a layout save pending: its deadline, in the future, is the only thing the router waits for.
    let save = h.r.layouts.deadline().expect("a layout save pending");
    assert!(save > due.at, "the save is not yet due");
    assert_eq!(
        h.r.next_wake(far_poll),
        save.min(far_poll),
        "the router waits"
    );

    h.r.takeover.state = TakeoverState::Idle;
    assert!(h.r.next_wake(far_poll) <= due.at, "due again after the end");
}

/// `d` as the milliseconds `RouterHarness::at` takes.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// The bound restarts once the state part is sent: the new server has `takeover_wait` from then to say `Ready`, even
/// past the first stage's bound; when it passes, the upgrade aborts, the channel is shut down and every window told.
#[test]
fn the_bound_restarts_when_the_state_part_is_sent_and_passing_it_aborts() {
    use witty_protocol::{AttachTo, ServerMsg};

    use crate::router::test_support::config;

    let mut h = RouterHarness::new(config());
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let _ = h.sent(1);
    let wait = ms(h.r.intervals.takeover_wait);
    let theirs = begin_handoff(&mut h, wait);

    let sent = wait - 1;
    h.msg(reports(PeerEvent::StateSent), RouterHarness::at(sent));
    h.tick(RouterHarness::at(sent + wait - 1));
    assert_eq!(
        h.r.takeover.state,
        TakeoverState::AwaitingReady,
        "aborted early"
    );
    assert!(
        !h.sent(1)
            .iter()
            .any(|m| matches!(m, ServerMsg::UpgradeAborted { .. })),
        "the window was told before the bound passed"
    );

    h.tick(RouterHarness::at(sent + wait));
    assert_eq!(h.r.takeover.state, TakeoverState::Idle, "not aborted");
    let told = h.sent(1);
    assert!(
        told.iter().any(|m| matches!(
            m,
            ServerMsg::UpgradeAborted { text } if text.as_str().contains("did not answer")
        )),
        "{told:?}"
    );
    let heard = abort::heard(&theirs);
    assert!(
        matches!(&heard[..], [abort::Said::Abort { reason }] if reason.as_str().contains("did not answer")),
        "{heard:?}"
    );
}

/// A tab whose placement falls due while a handoff runs waits for its end: placed then, the new server would not
/// take its terminal over. Once the handoff is over, it is placed in the next turn.
#[test]
fn a_placement_due_while_a_handoff_runs_waits_for_its_end() {
    use witty_core::WindowId;
    use witty_protocol::{AttachTo, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec};

    use crate::router::test_support::config;

    let mut cfg = config();
    cfg.context = Box::new(crate::NoContext);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let ws =
        h.r.connections
            .workspace_of(WindowId::from(1))
            .expect("a workspace");
    let tabs = |h: &RouterHarness| h.r.model.workspace(ws).map_or(0, |wk| wk.tabs.len());
    let mut prefs = ClientPrefs::default();
    prefs.auto_workspace_per_repo = true;
    h.from(1, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(WirePath::new("/repo/b".to_owned()).expect("within the cap"));
    h.from(
        1,
        ClientMsg::Launch {
            spec,
            place: LaunchPlace::NewTab,
        },
        RouterHarness::at(0),
    );
    assert_eq!(tabs(&h), 1, "placed before its lookup or its wait ended");
    let specs = h.specs().len();

    h.r.takeover.state = TakeoverState::Paused;
    let wait = ms(h.r.intervals.placement_wait);
    h.tick(RouterHarness::at(wait));
    h.tick(RouterHarness::at(2 * wait));
    assert_eq!(tabs(&h), 1, "placed while the handoff ran");
    assert_eq!(
        h.specs().len(),
        specs,
        "a terminal started while the handoff ran"
    );

    h.r.takeover.state = TakeoverState::Idle;
    h.tick(RouterHarness::at(2 * wait + 1));
    assert_eq!(tabs(&h), 2, "not placed once the handoff ended");
}

/// After an abort the timers that serve what waited run only once the held commands are replayed, so the order stays
/// held commands, then `UpgradeAborted`, then placements: a tab whose placement fell due during the handoff is not
/// placed in the abort's turn, nor while a held command waits to be replayed.
#[test]
fn a_due_placement_waits_until_the_held_commands_are_replayed() {
    use witty_core::WindowId;
    use witty_protocol::{AttachTo, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg};

    use crate::router::Wake;
    use crate::router::test_support::config;

    let mut cfg = config();
    cfg.context = Box::new(crate::NoContext);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let ws =
        h.r.connections
            .workspace_of(WindowId::from(1))
            .expect("a workspace");
    let tabs = |h: &RouterHarness| h.r.model.workspace(ws).map_or(0, |wk| wk.tabs.len());
    let mut prefs = ClientPrefs::default();
    prefs.auto_workspace_per_repo = true;
    h.from(1, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(WirePath::new("/repo/b".to_owned()).expect("within the cap"));
    h.from(
        1,
        ClientMsg::Launch {
            spec,
            place: LaunchPlace::NewTab,
        },
        RouterHarness::at(0),
    );
    assert_eq!(tabs(&h), 1, "placed before its wait ended");
    let _ = h.sent(1);
    let _theirs = begin_handoff(&mut h, 3_600_000);
    let past = ms(h.r.intervals.placement_wait) + 1;
    h.from(1, ClientMsg::Sync { id: 1 }, RouterHarness::at(1));
    h.from(
        1,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(1),
    );
    h.from(1, ClientMsg::Sync { id: 2 }, RouterHarness::at(1));
    assert_eq!(tabs(&h), 1, "served during the handoff");

    let failed = reports(PeerEvent::Failed("the test says no".to_owned()));
    let mut next_poll = h.next_poll;
    let _ = h.r.turn(
        Wake::Msg(failed),
        RouterHarness::at(past),
        &mut None,
        &mut next_poll,
    );
    assert_eq!(tabs(&h), 1, "placed in the abort's turn");
    h.tick(RouterHarness::at(past));
    assert_eq!(tabs(&h), 3, "the held new tab, then the placed one");
    let sent = h.sent(1);
    let synced = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::Synced { id: 2 }))
        .expect("the held Sync answered");
    let told = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::UpgradeAborted { .. }))
        .expect("told of the abort");
    assert!(synced < told, "told before the held commands ran: {sent:?}");
}

/// The writer wait after the pause looks once more, one poll after its deadline passed: a reply the emulator queued
/// as a reader parked, written a moment past the deadline, does not abort the upgrade. A wait with no last look
/// fails at the deadline.
#[test]
fn the_writer_wait_after_the_pause_looks_once_more_past_its_deadline() {
    use witty_protocol::AttachTo;

    use crate::router::test_support::config;

    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let script = h.terminal(t);
    // The writer holds the reply for three looks; two are taken here, so it is written by the next but one.
    let reply_waits_one_more_look = |h: &RouterHarness| {
        script.read_input_only_while_unpaused();
        let io = h.r.terminals.get(t).expect("the terminal");
        io.write(b"reply".to_vec());
        assert!(io.input_waiting() && io.input_waiting(), "the reply waits");
    };

    reply_waits_one_more_look(&h);
    assert_eq!(
        h.r.wait_for_writers(Instant::now(), true),
        Ok(()),
        "the last look"
    );
    assert_eq!(script.take_written(), b"reply");

    reply_waits_one_more_look(&h);
    let failed = h.r.wait_for_writers(Instant::now(), false);
    assert!(
        failed.is_err_and(|why| why.contains("has input it has not read")),
        "no last look"
    );
}

/// The window that reopens when the layout was not kept: the one focused last, only if it is among the windows;
/// else the lowest id; `None` only with no window.
#[test]
fn the_survivor_is_the_focused_window_only_if_it_is_among_them() {
    let w = WindowId::from;
    let ids = || [w(3), w(2), w(5)].into_iter();
    assert_eq!(survivor(Some(w(5)), ids()), Some(w(5)));
    assert_eq!(survivor(None, ids()), Some(w(2)), "the oldest");
    assert_eq!(
        survivor(Some(w(9)), ids()),
        Some(w(2)),
        "the focused window is gone"
    );
    assert_eq!(survivor(Some(w(9)), std::iter::empty()), None);
    assert_eq!(survivor(None, std::iter::empty()), None);
}

/// A plain attach whose wait for the relaunched windows ends while a handoff runs waits for that handoff; after an
/// abort it opens as an Overview window and is still asked to show the Overview.
#[test]
fn a_reattach_bound_passed_during_a_handoff_still_asks_for_the_overview() {
    use std::collections::BTreeSet;

    use witty_protocol::{AttachTo, OverviewRequest, ServerMsg};

    use crate::router::test_support::config;

    let mut h = RouterHarness::new(config());
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let ws =
        h.r.connections
            .workspace_of(WindowId::from(1))
            .expect("a workspace");
    h.from(1, ClientMsg::Detach, RouterHarness::at(0));
    h.r.begin_reattach(BTreeSet::from([ws]));
    h.attach(2, AttachTo::Default);
    h.r.takeover.state = TakeoverState::Paused;
    let bound = ms(h.r.intervals.reattach_wait);
    h.tick(RouterHarness::at(bound));
    assert!(h.r.reattach.is_none(), "the wait ended");
    assert!(h.sent(2).is_empty(), "answered during the handoff");

    h.r.takeover.state = TakeoverState::Idle;
    h.msg(
        RouterMsg::Takeover(TakeoverMsg::Replayed {
            why: "a test".to_owned(),
        }),
        RouterHarness::at(bound + 1),
    );
    let sent = h.sent(2);
    assert!(
        sent.contains(&ServerMsg::OverviewRequest(OverviewRequest::Show)),
        "{sent:?}"
    );
}
