//! A restored terminal's held command, answered at a `now` the test chooses: the busy poll's timing, which the
//! integration tests in `tests/restore.rs` cannot control; and a restore that panics, which they cannot cause.

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_agents::{AgentCmd, AgentService};
use jetty_core::{
    AdapterId, AgentSessionId, LaunchPlan, LaunchRequest, LayoutStore, SavedAgent, SavedLayout,
    SavedPane, SavedTab, SavedTerminal, SavedWorkspace, SessionId, SessionRecord, SessionStore,
    StoreError, TerminalId, UnixSeconds, WindowId,
};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg, SplitDir};

use crate::layout_saver::SAVE_DELAY;
use crate::router::test_support::{KeeperCalls, LIVENESS, RouterHarness, config, orphan_keeper};
use crate::router::{RouterEnd, RouterMsg, Turn, Wake};

/// The command the restored terminal holds.
const HELD: &str = "echo held-42";

/// A saved layout of one workspace with one terminal, whose shell was running [`HELD`].
struct HeldLayout;

impl LayoutStore for HeldLayout {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(held_layout())
    }

    fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
        Ok(())
    }
}

/// The layout [`HeldLayout`] loads.
fn held_layout() -> SavedLayout {
    SavedLayout {
        workspaces: vec![SavedWorkspace {
            id: None,
            name: "restored".into(),
            renamed: false,
            repo: None,
            tabs: vec![SavedTab {
                id: None,
                tree: SavedPane::Leaf(SavedTerminal {
                    title: "a".into(),
                    running: Some(HELD.to_owned()),
                    ..SavedTerminal::default()
                }),
                focused: 0,
                custom_title: None,
            }],
            active_tab: 0,
            scratch: None,
            shown: false,
        }],
    }
}

/// Loads `loads`, and sends every layout saved on a channel.
struct SendingLayouts {
    loads: SavedLayout,
    saved: Sender<SavedLayout>,
}

impl LayoutStore for SendingLayouts {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(self.loads.clone())
    }

    fn save(&self, layout: &SavedLayout) -> Result<(), StoreError> {
        let _ = self.saved.send(layout.clone());
        Ok(())
    }
}

/// A harness whose layouts load `loads`, and the layouts it saves.
fn saving_harness(loads: SavedLayout) -> (RouterHarness, Receiver<SavedLayout>) {
    let (tx, rx) = unbounded();
    let mut cfg = config();
    cfg.layouts = Box::new(SendingLayouts { loads, saved: tx });
    (RouterHarness::new(cfg), rx)
}

/// Terminal `t`'s leaf in `layout`.
fn leaf(layout: &SavedLayout, t: TerminalId) -> Option<SavedTerminal> {
    layout
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|tab| tab.tree.terminals()))
        .find(|l| l.id == Some(t))
        .cloned()
}

/// The next layout saved whose leaf for `t` passes `cond`, waiting at most [`LIVENESS`] for each save.
fn next_save(
    saves: &Receiver<SavedLayout>,
    t: TerminalId,
    cond: impl Fn(&SavedTerminal) -> bool,
) -> SavedLayout {
    loop {
        let layout = saves
            .recv_timeout(LIVENESS)
            .expect("a save within LIVENESS");
        if leaf(&layout, t).is_some_and(|l| cond(&l)) {
            return layout;
        }
    }
}

/// A new tab is saved in the turn that made it, though the clock never passes the save delay (#444); a ratio change
/// after it still waits the delay.
#[test]
fn a_new_tab_is_saved_in_the_turn_that_made_it() {
    let (mut h, saves) = saving_harness(SavedLayout::default());
    let t0 = RouterHarness::at(0);
    h.attach(1, AttachTo::Default);
    let before: Vec<TerminalId> = h.r.terminals.ids().collect();

    h.from(1, ClientMsg::NewTab { cwd_from: None }, t0);

    let new =
        h.r.terminals
            .ids()
            .find(|t| !before.contains(t))
            .expect("the new tab's terminal");
    next_save(&saves, new, |_| true);

    // A split saves at once too; the drag of its ratio then waits the delay.
    h.from(
        1,
        ClientMsg::Split {
            term: new.into(),
            dir: SplitDir::Right,
        },
        t0,
    );
    let other =
        h.r.terminals
            .ids()
            .find(|t| *t != new && !before.contains(t))
            .expect("the split's terminal");
    let ws = h.r.model.workspace_of(new).expect("its workspace");
    let tab =
        h.r.model
            .workspace(ws)
            .and_then(|w| {
                w.tabs
                    .iter()
                    .find(|tab| tab.layout.terminals().contains(&new))
            })
            .map(|tab| tab.id)
            .expect("its tab");
    h.from(
        1,
        ClientMsg::SetRatio {
            tab: tab.into(),
            a: new.into(),
            b: other.into(),
            ratio: 0.3,
        },
        t0,
    );
    assert_eq!(h.r.layouts.deadline(), Some(t0.at + SAVE_DELAY));
}

/// A held command dismissed at the re-run prompt is saved in that turn (#576), so a crash after it does not offer
/// it again.
#[test]
fn a_held_command_taken_is_saved_in_that_turn() {
    let (mut h, saves) = saving_harness(held_layout());
    let t0 = RouterHarness::at(0);
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let t: TerminalId = h.r.connections.terms_of(WindowId::from(1))[0];
    next_save(&saves, t, |l| l.held.as_deref() == Some(HELD));

    h.from(
        1,
        ClientMsg::AnswerHeld {
            term: t.into(),
            run: false,
        },
        t0,
    );

    next_save(&saves, t, |l| l.held.is_none());
}

#[test]
fn a_held_command_waits_for_a_program_started_since_the_last_poll() {
    let mut cfg = config();
    cfg.layouts = Box::new(HeldLayout);
    let mut h = RouterHarness::new(cfg);
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let t: TerminalId = h.r.connections.terms_of(WindowId::from(1))[0];
    let held = |h: &RouterHarness| h.r.model.terminal(t).and_then(|i| i.held.clone());
    assert_eq!(
        held(&h).as_deref(),
        Some(HELD),
        "restored with its command held"
    );

    // The poll sees the shell in the foreground.
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let now = RouterHarness::at(ms(poll));
    h.tick(now);
    assert_eq!(
        h.r.status.board().sampled_shell_foreground(t),
        Some(true),
        "the poll sampled the shell"
    );

    // A program starts after that poll, and the held command is answered before the next one.
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let script = h.terminal(t);
    let _ = script.take_written();
    script.set_foreground(Some(shell + 1));
    let _ = h.sent(1);
    h.from(
        1,
        ClientMsg::AnswerHeld {
            term: t.into(),
            run: true,
        },
        now,
    );

    let typed = String::from_utf8_lossy(&script.take_written()).into_owned();
    assert!(!typed.contains(HELD), "typed into the program: {typed:?}");
    assert_eq!(held(&h).as_deref(), Some(HELD), "the command is still held");
    let told = h.sent(1).iter().any(
        |m| matches!(m, ServerMsg::Notice { text } if text.as_str().contains("held command waits")),
    );
    assert!(told, "the window was not told the command waits");
}

/// Agents whose resume command panics, so restoring an agent's terminal panics.
struct PanickingResume;

impl AgentService for PanickingResume {
    fn send(&self, _: AgentCmd) {}

    fn launch_plan(&self, _: &AdapterId, _: &LaunchRequest) -> Option<LaunchPlan> {
        None
    }

    fn resume_command(&self, _: &AdapterId, _: &AgentSessionId) -> Option<Vec<String>> {
        panic!("deliberate panic in resume_command");
    }
}

/// Recently closed holding one session.
struct OneClosed;

impl SessionStore for OneClosed {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(vec![SessionRecord {
            id: SessionId::from(1),
            cwd: None,
            title: "closed".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: None,
            agent: None,
            profile: None,
        }])
    }

    fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A workspace of two tabs: an agent's terminal with a session to resume, and terminal 5.
fn agent_layout() -> SavedLayout {
    let tab = |leaf: SavedTerminal| SavedTab {
        id: None,
        tree: SavedPane::Leaf(leaf),
        focused: 0,
        custom_title: None,
    };
    SavedLayout {
        workspaces: vec![SavedWorkspace {
            id: None,
            name: "restored".into(),
            renamed: false,
            repo: None,
            tabs: vec![
                tab(SavedTerminal {
                    title: "agent".into(),
                    agent: Some(SavedAgent {
                        adapter: AdapterId::new("claude-code").expect("adapter id"),
                        session: Some(AgentSessionId::new("s-1").expect("session id")),
                    }),
                    ..SavedTerminal::default()
                }),
                tab(SavedTerminal {
                    id: Some(TerminalId::from(5)),
                    title: "five".into(),
                    ..SavedTerminal::default()
                }),
            ],
            active_tab: 0,
            scratch: None,
            shown: false,
        }],
    }
}

/// A harness whose restore panics (in the agent's resume command), whose keeper hands over `orphans`, and whose
/// Recently closed holds one session; and what the keeper is asked.
fn panicking_restore(orphans: &[u64]) -> (RouterHarness, KeeperCalls) {
    let (tx, _saves) = unbounded();
    let mut cfg = config();
    cfg.agents = Arc::new(PanickingResume);
    cfg.layouts = Box::new(SendingLayouts {
        loads: agent_layout(),
        saved: tx,
    });
    cfg.store = Box::new(OneClosed);
    let calls = orphan_keeper(&mut cfg, orphans);
    (RouterHarness::new(cfg), calls)
}

/// A restore that panics (#431) leaves no orphan closed: the model is rebuilt from Recently closed and every
/// orphan goes to "Recovered", one tab each, held by the router.
#[test]
fn a_restore_that_panics_recovers_every_orphan() {
    let (mut h, calls) = panicking_restore(&[5, 9]);

    h.r.take_orphans();
    h.r.restore_layouts();

    let (five, nine) = (TerminalId::from(5), TerminalId::from(9));
    for t in [five, nine] {
        assert_eq!(
            calls.closes(t),
            0,
            "terminal {t:?} was closed: {:?}",
            calls.all()
        );
        assert!(h.r.terminals.get(t).is_some(), "terminal {t:?} is not held");
    }
    let workspaces: Vec<_> = h.r.model.workspaces().collect();
    assert_eq!(workspaces.len(), 1, "one workspace: {workspaces:?}");
    let recovered = workspaces[0];
    assert_eq!(recovered.name, "Recovered");
    let tabs: Vec<Vec<TerminalId>> = recovered
        .tabs
        .iter()
        .map(|tab| tab.layout.terminals())
        .collect();
    assert_eq!(tabs, vec![vec![five], vec![nine]]);
    let closed: Vec<SessionId> = h.r.model.recently_closed().iter().map(|r| r.id).collect();
    assert_eq!(
        closed,
        vec![SessionId::from(1)],
        "Recently closed lost its record"
    );
}

/// A restore that panics with no orphan restores nothing and closes nothing.
#[test]
fn a_restore_that_panics_without_orphans_restores_nothing() {
    let (mut h, calls) = panicking_restore(&[]);

    h.r.take_orphans();
    h.r.restore_layouts();

    assert_eq!(h.r.model.workspaces().count(), 0);
    assert_eq!(calls.all(), Vec::new());
    assert_eq!(h.r.model.recently_closed().len(), 1);
}

/// Orphan `id` of program `pid`, as the keeper hands one over after the take: stand-in descriptors (a scripted
/// terminal opens no PTY), and the sender of its exit code, which the test keeps so the code never comes.
fn late(id: TerminalId, pid: u32) -> (crate::Orphan, Sender<Option<i32>>) {
    let null =
        || -> std::os::fd::OwnedFd { std::fs::File::open("/dev/null").expect("/dev/null").into() };
    let (tx, exit) = unbounded();
    let orphan = crate::Orphan {
        id,
        pid,
        master: null(),
        pidfd: null(),
        exit,
    };
    (orphan, tx)
}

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

/// A late orphan whose id a terminal of this server has, another program (#438: an id this server issued before the
/// orphan came) is closed in the keeper; the terminal held here is not killed.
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
    let (_older, ours) = jetty_platform::seq_pair().expect("pair");
    let upgrade = crate::Upgrade {
        channel: ours,
        old: std::process::id(),
        bind_own: Box::new(|| Err("injected: no listeners".to_owned())),
        install_integration: Box::new(|| None),
        fail_at: None,
        speaks: jetty_protocol::handoff::TAKEOVER_PROTO,
    };
    let plan = crate::listener::ListenPlan {
        router: unbounded().0,
        epoch: std::time::Instant::now(),
        budget: crate::QueueBudget::default(),
        latency: Arc::new(crate::latency::KeyStamps::new(false)),
        shutdown: jetty_platform::shutdown_listener,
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
            .map(|tab| tab.layout.terminals())
            .collect();
    assert_eq!(recovered, vec![vec![nine]]);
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
