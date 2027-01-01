//! #103: a consent question a window left open is asked again when that window goes without answering (a lost
//! connection, a `Detach`, a close, a drop mid-loop), of the next window that shows its terminal, once.
//! #634: a question dropped with its terminal, unanswered, is reported to the host (`ConsentDropped`).

use witty_core::{AdapterId, AgentEvent, GlobalIntegration, TerminalId, WindowId, WorkspaceId};
use witty_protocol::{
    AttachTo, ClientMsg, ConsentAbout, ConsentChoice, ConsentView, ServerMsg, WireText,
    WorkspaceTarget,
};

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use parking_lot::Mutex;
use witty_agents::conformance::{ExpectedService, agent_service_conformance};
use witty_agents::{AgentCmd, AgentService, ControlSink};
use witty_core::{AgentSessionId, LaunchPlan, LaunchRequest};

use super::consent_view;
use crate::client::{Outgoing, QueueBudget};
use crate::router::test_support::{self, CwdPanicSpawner, RouterHarness, config, memory_link};
use crate::router::{Moment, RouterMsg};

const PATH: &str = "/home/me/.claude/settings.json";
const NEWER: &str = "/home/me/.claude/newer.json";

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

fn at(ms: u64) -> Moment {
    RouterHarness::at(ms)
}

/// The agent host asks to add Claude Code's integration at `path` for terminal `t`.
fn needed(t: TerminalId, path: &str) -> RouterMsg {
    RouterMsg::Agent(AgentEvent::ConsentNeeded {
        terminal: t,
        adapter: AdapterId::new("claude-code").expect("adapter id"),
        agent_name: "Claude Code".into(),
        integration: GlobalIntegration {
            path: path.into(),
            addition: "{\"hooks\":{}}".into(),
            summary: "summary".into(),
        },
        file_exists: true,
    })
}

/// The consent requests in `sent`, in order.
fn consents(sent: &[ServerMsg]) -> Vec<ConsentView> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::ConsentRequest(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

/// Window `n` answers for `adapter`.
fn answer(h: &mut RouterHarness, n: u64, adapter: &str, choice: ConsentChoice) {
    h.from(
        n,
        ClientMsg::Consent {
            adapter: WireText::cut(adapter),
            about: ConsentAbout::Activity,
            choice,
        },
        at(0),
    );
}

/// A harness whose status and busy polls stay out of these turns.
fn harness() -> RouterHarness {
    let mut h = RouterHarness::new(config());
    h.next_poll = at(3_600_000).at;
    h
}

/// Window 1 shows a new workspace `ws` with terminal `t`, and was asked about `PATH` for `t`; what it was sent so
/// far is taken.
struct Asked {
    h: RouterHarness,
    ws: WorkspaceId,
    t: TerminalId,
    view: ConsentView,
}

fn asked() -> Asked {
    let mut h = harness();
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let ws = h.r.connections.workspace_of(w(1)).expect("window 1's");
    let t = h.r.connections.terms_of(w(1))[0];
    h.msg(needed(t, PATH), at(0));
    let sent = consents(&h.sent(1));
    assert_eq!(sent.len(), 1, "window 1 is asked: {sent:?}");
    let view = sent[0].clone();
    Asked { h, ws, t, view }
}

/// Window `n` attaches workspace `ws`; the consent requests it was sent.
fn attach_and_take(h: &mut RouterHarness, n: u64, ws: WorkspaceId) -> Vec<ConsentView> {
    h.attach(n, AttachTo::Workspace(ws.into()));
    assert_eq!(h.r.connections.workspace_of(w(n)), Some(ws), "attached");
    consents(&h.sent(n))
}

#[test]
fn a_question_left_open_by_a_lost_window_is_asked_again() {
    let Asked {
        mut h, ws, view, ..
    } = asked();
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [view]);
}

#[test]
fn an_answered_question_is_not_asked_again() {
    let Asked { mut h, ws, .. } = asked();
    answer(&mut h, 1, "claude-code", ConsentChoice::NotNow);
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), []);
}

#[test]
fn an_answer_naming_an_invalid_adapter_leaves_the_question_open() {
    let Asked {
        mut h, ws, view, ..
    } = asked();
    answer(&mut h, 1, "Not Valid", ConsentChoice::Add);
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [view]);
}

#[test]
fn a_question_left_open_by_a_detach_is_asked_again() {
    let Asked {
        mut h, ws, view, ..
    } = asked();
    h.from(1, ClientMsg::Detach, at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [view]);
}

/// [`asked`], then `t`'s tab moves to window 2's new workspace while window 1 has the question open; what window 2
/// was sent so far is taken. Window 1 going would ask window 2.
fn moved() -> Asked {
    let Asked { mut h, ws, t, view } = asked();
    // A second tab keeps window 1's workspace once `t`'s tab leaves.
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let other = h.r.connections.workspace_of(w(2)).expect("window 2's");
    let tab = h.r.model.workspace(ws).expect("ws").tabs[0].id;
    h.from(
        1,
        ClientMsg::MoveTabToWorkspace {
            tab: tab.into(),
            to: WorkspaceTarget::Existing(other.into()),
        },
        at(0),
    );
    assert_eq!(h.r.connections.holder_of(t), Some(w(2)), "the tab moved");
    let sent = consents(&h.sent(2));
    assert_eq!(sent, [], "window 1 still has it open");
    Asked { h, ws, t, view }
}

/// The terminal's tab moved to window 2's workspace while window 1 had the question open: window 2 is not asked
/// while window 1 may still answer, and is asked in the turn window 1 goes.
#[test]
fn a_moved_terminals_question_goes_to_its_new_window_when_the_old_one_goes() {
    let Asked { mut h, view, .. } = moved();
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(consents(&h.sent(2)), [view], "asked in that same turn");
}

/// Window 2's messages once the server has ended: closed, and never asked first.
fn closed_unasked(h: &mut RouterHarness) {
    let sent = h.sent(2);
    assert!(
        matches!(sent.last(), Some(ServerMsg::WindowClosed)),
        "window 2 is closed: {sent:?}"
    );
    assert_eq!(consents(&sent), [], "never asked on the way out");
}

/// A panic that cuts ending everything short (here as it notes the folders) leaves every terminal running in its
/// window. Closing window 1 then runs no consent work before a window is told `WindowClosed`, and asks window 2,
/// which shows the terminal and is closed next, nothing.
#[test]
fn a_panic_asks_no_window_on_the_way_out() {
    let spawner = Arc::new(CwdPanicSpawner::default());
    let mut r = test_support::router_with(spawner.clone());
    let cuts = Arc::new(AtomicUsize::new(0));
    let link = |n: u64, attach: AttachTo| {
        memory_link(w(n), attach, QueueBudget::default(), Arc::clone(&cuts))
    };
    let (l1, _inbox1) = link(1, AttachTo::Default);
    let (l2, inbox2) = link(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    r.attach(l1);
    r.attach(l2);
    let t = r.connections.terms_of(w(2))[0];
    // Window 1 has the question for `t` open (`t`'s tab moved to window 2 since).
    let claude = AdapterId::new("claude-code").expect("adapter id");
    let integration = GlobalIntegration {
        path: PATH.into(),
        addition: "{}".into(),
        summary: "summary".into(),
    };
    let view = consent_view(&claude, "Claude Code".into(), integration, true).expect("in the caps");
    r.agents.ask(w(1), t, claude, view);
    spawner.cwd.store(true, Ordering::SeqCst);

    r.end_after_panic();

    let mut sent = Vec::new();
    while let Ok(o) = inbox2.rx.try_recv() {
        match o {
            Outgoing::Msg(m) | Outgoing::Close(m) => sent.push(m),
            Outgoing::Latest => inbox2.latest.take_into(&mut sent),
            _ => {}
        }
    }
    assert!(r.terminals.ids().any(|id| id == t), "t still runs");
    assert!(
        matches!(sent.last(), Some(ServerMsg::WindowClosed)),
        "window 2 is closed: {sent:?}"
    );
    assert_eq!(consents(&sent), [], "never asked on the way out");
}

/// Quit and End Everything, and a shutdown, end every terminal before they close a window: no window is asked
/// on the way out.
#[test]
fn ending_everything_asks_no_window() {
    let Asked { mut h, .. } = moved();
    h.from(1, ClientMsg::QuitAll, at(0));
    closed_unasked(&mut h);

    let Asked { mut h, .. } = moved();
    h.r.stop_for_restart();
    closed_unasked(&mut h);
}

/// Letting a connection go asks no window by itself: the server's end and an upgrade's handoff let every window
/// go that way, about to close or hand over the rest. A lost window asks through `let_go`.
#[test]
fn removing_a_connection_asks_no_other_window() {
    let Asked { mut h, .. } = moved();
    assert!(h.r.remove_connection(w(1)).is_some());
    assert_eq!(consents(&h.sent(2)), []);
}

#[test]
fn an_exited_terminals_open_question_is_not_held() {
    let Asked { mut h, ws, t, .. } = asked();
    // A second tab keeps the workspace once `t` exits.
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    h.terminal(t).exit(Some(0));
    h.tick(at(1));
    assert!(h.r.model.terminal(t).is_none(), "t exited");
    h.msg(RouterMsg::ClientGone(w(1)), at(1));
    let held = h.r.agents.take_held(t);
    assert!(held.is_empty(), "{held:?}");
    assert_eq!(attach_and_take(&mut h, 2, ws), []);
}

#[test]
fn a_newer_question_for_the_same_adapter_replaces_the_open_one() {
    let Asked { mut h, ws, t, .. } = asked();
    h.msg(needed(t, NEWER), at(0));
    let sent = consents(&h.sent(1));
    assert_eq!(sent.len(), 1, "{sent:?}");
    let newer = sent[0].clone();
    assert_eq!(newer.path.as_str(), NEWER);
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [newer]);
}

/// A window closed by the server (its workspace ended, Quit all) with the question open: it is held again.
#[test]
fn a_question_left_open_by_a_closed_window_is_held_again() {
    let Asked { mut h, t, view, .. } = asked();
    h.r.close_window(w(1));
    assert!(h.r.connections.get(w(1)).is_none(), "window 1 closed");
    let claude = AdapterId::new("claude-code").expect("adapter id");
    assert_eq!(h.r.agents.take_held(t), [(claude, view)]);
}

/// The issue's comment: a held question taken for a window that is marked overflowed in the same turn (its queue
/// refuses the request) goes back to held when that window is let go, and the next window is asked.
#[test]
fn a_window_dropped_mid_loop_loses_no_held_question() {
    let mut h = harness();
    // Window 2 makes workspace `ws` and leaves it detached: the question for `t` is held.
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let ws = h.r.connections.workspace_of(w(2)).expect("window 2's");
    let t = h.r.connections.terms_of(w(2))[0];
    h.from(2, ClientMsg::Detach, at(0));
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    h.msg(needed(t, PATH), at(0));
    assert_eq!(consents(&h.sent(1)), [], "no window holds t: held");

    h.r.connections.mark_overflowed(w(1));
    h.r.terminals_entered(w(1), &[t]);
    h.r.drop_overflowed();
    assert!(h.r.connections.any(w(1)).is_none(), "window 1 was let go");

    let sent = attach_and_take(&mut h, 3, ws);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].path.as_str(), PATH);
}

/// The notices in `sent`.
fn notices(sent: &[ServerMsg]) -> Vec<String> {
    let text = |m: &ServerMsg| match m {
        ServerMsg::Notice { text } => Some(text.to_string()),
        _ => None,
    };
    sent.iter().filter_map(text).collect()
}

/// The host can have something to say as the server starts, before there is a window. One that attaches reads it, once.
#[test]
fn what_the_host_says_to_no_window_waits_for_one() {
    let mut h = harness();
    let say = |text: &str| RouterMsg::Agent(AgentEvent::Notice(text.to_owned()));
    for text in ["0", "1", "2", "3", "4"] {
        h.msg(say(text), at(0));
    }
    h.attach(1, AttachTo::Default);
    assert_eq!(notices(&h.sent(1)), ["1\n2\n3\n4"], "the last ones");

    h.msg(say("now"), at(0));
    assert_eq!(notices(&h.sent(1)), ["now"]);
    h.attach(2, AttachTo::Overview);
    assert_eq!(notices(&h.sent(2)), Vec::<String>::new());
}

/// A held question taken for a window the router no longer has is held again, never noted as asked of nobody.
#[test]
fn a_question_taken_for_a_window_already_gone_is_held_again() {
    let mut h = harness();
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let ws = h.r.connections.workspace_of(w(1)).expect("window 1's");
    let t = h.r.connections.terms_of(w(1))[0];
    h.from(1, ClientMsg::Detach, at(0));
    h.msg(needed(t, PATH), at(0));

    h.r.terminals_entered(w(1), &[t]);

    let sent = attach_and_take(&mut h, 2, ws);
    assert_eq!(sent.len(), 1, "{sent:?}");
}

/// Records the commands sent to the agent host; shared with the tests of `state` and `messages`.
#[derive(Default)]
pub(in crate::router) struct Recorder(Mutex<Vec<AgentCmd>>, AtomicBool, Mutex<Option<usize>>);

impl AgentService for Recorder {
    fn send(&self, cmd: AgentCmd) {
        self.0.lock().push(cmd);
    }

    fn launch_plan(&self, _: &AdapterId, _: &LaunchRequest) -> Option<LaunchPlan> {
        None
    }

    fn resume_command(&self, _: &AdapterId, session: &AgentSessionId) -> Option<Vec<String>> {
        Some(vec!["claude".into(), format!("--resume={session}")])
    }

    fn restart_command(
        &self,
        _: &AdapterId,
        session: Option<&AgentSessionId>,
    ) -> Option<Vec<String>> {
        let session = session.map_or("none", AgentSessionId::as_str);
        Some(vec!["again".into(), session.to_owned()])
    }

    fn listen_control(&self, _: &Path, _: Arc<dyn ControlSink>) -> bool {
        let mut failures = self.2.lock();
        let opens = *failures == Some(0);
        *failures = failures.map(|n| n.saturating_sub(1));
        self.1.fetch_or(opens, Ordering::SeqCst);
        opens
    }

    fn release_control(&self) {
        self.1.store(false, Ordering::SeqCst);
    }
}

impl Recorder {
    /// Every command sent so far, taken.
    pub(in crate::router) fn take(&self) -> Vec<AgentCmd> {
        std::mem::take(&mut *self.0.lock())
    }

    /// From now on this says that it opens the control socket, after the next `failures` times. One never told so serves
    /// none.
    pub(in crate::router) fn open_control_after(&self, failures: usize) {
        *self.2.lock() = Some(failures);
    }

    /// Whether the control socket is open.
    pub(in crate::router) fn takes_calls(&self) -> bool {
        self.1.load(Ordering::SeqCst)
    }

    /// The `ConsentDropped` commands sent so far, taken with every other command.
    fn dropped(&self) -> Vec<AgentCmd> {
        self.take()
            .into_iter()
            .filter(|c| matches!(c, AgentCmd::ConsentDropped { .. }))
            .collect()
    }
}

/// [`harness`] talking to a [`Recorder`] host.
fn recorded() -> (RouterHarness, Arc<Recorder>) {
    let host = Arc::new(Recorder::default());
    let mut cfg = config();
    cfg.agents = Arc::clone(&host) as Arc<dyn AgentService>;
    let mut h = RouterHarness::new(cfg);
    h.next_poll = at(3_600_000).at;
    (h, host)
}

#[test]
fn a_detected_agent_gets_the_program_title_once_per_change_and_again_on_replacement() {
    let (mut h, host) = recorded();
    let (terminal, _) = detached_pair(&mut h);
    h.r.model.set_title(terminal, "First".into());
    let detected = AgentEvent::Detected {
        icon: None,
        terminal,
        adapter: AdapterId::generic(),
        name: "Agent".into(),
    };
    h.r.agent_event(detected.clone());
    h.r.poll_status();
    h.r.poll_status();
    h.r.model.set_title(terminal, "Second".into());
    h.r.poll_status();
    h.r.agent_event(detected);
    h.r.poll_status();
    let titles: Vec<_> = host
        .take()
        .into_iter()
        .filter_map(|c| match c {
            AgentCmd::TerminalTitle { terminal: t, title } if t == terminal => Some(title),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["First", "Second", "Second"]);
    h.r.agent_event(AgentEvent::Session {
        terminal,
        session: witty_core::AgentSessionId::new("s1").unwrap(),
    });
    assert!(h.r.detected(terminal).unwrap().session.is_some());
    h.r.agent_event(AgentEvent::SessionCleared { terminal });
    assert!(h.r.detected(terminal).unwrap().session.is_none());
}

/// What is saved of a terminal has no session to resume while nothing was said in it: the agent would find none.
#[test]
fn a_session_without_a_conversation_is_not_saved() {
    let (mut h, _host) = recorded();
    let (terminal, _) = detached_pair(&mut h);
    h.r.agent_event(AgentEvent::Detected {
        icon: None,
        terminal,
        adapter: AdapterId::generic(),
        name: "Agent".into(),
    });
    let id = |s| witty_core::AgentSessionId::new(s).unwrap();
    let conversation = |s, exists| AgentEvent::Conversation {
        terminal,
        session: id(s),
        exists,
    };
    let session = |h: &RouterHarness| h.r.detected(terminal).unwrap().session.clone();
    h.r.agent_event(AgentEvent::Session {
        terminal,
        session: id("s1"),
    });
    h.r.agent_event(conversation("another", false));
    assert_eq!(session(&h), Some(id("s1")));
    h.r.agent_event(conversation("s1", false));
    assert_eq!(session(&h), None);
    h.r.agent_event(conversation("s1", true));
    assert_eq!(session(&h), Some(id("s1")));
}

fn claude_dropped() -> AgentCmd {
    AgentCmd::ConsentDropped {
        adapter: AdapterId::new("claude-code").expect("adapter id"),
    }
}

/// Window 1 makes a workspace with two tabs and detaches; the first tab's terminal and the second's.
fn detached_pair(h: &mut RouterHarness) -> (TerminalId, TerminalId) {
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    let ts = h.r.connections.terms_of(w(1));
    assert_eq!(ts.len(), 2, "{ts:?}");
    h.from(1, ClientMsg::Detach, at(0));
    (ts[0], ts[1])
}

/// Terminal `t` exits and the router sees it.
fn exits(h: &mut RouterHarness, t: TerminalId) {
    h.terminal(t).exit(Some(0));
    h.tick(at(1));
    assert!(h.r.model.terminal(t).is_none(), "{t:?} exited");
}

/// #634: a question held for a terminal no window shows is dropped when that terminal exits, and the host is told
/// once, so the next detection asks again.
#[test]
fn a_held_question_dropped_with_its_terminal_is_reported_to_the_host() {
    let (mut h, host) = recorded();
    let (t, _) = detached_pair(&mut h);
    h.msg(needed(t, PATH), at(0));
    assert_eq!(host.dropped(), [], "held, not dropped");

    exits(&mut h, t);
    assert_eq!(host.dropped(), [claude_dropped()]);
    assert_eq!(h.r.agents.take_held(t), []);
    h.tick(at(2));
    assert_eq!(host.dropped(), [], "once");
}

/// A question asked of a window stays open there when its terminal exits: the window may still answer it (the
/// integration is global), so the host is not told. It is told when that window goes without answering.
#[test]
fn an_asked_question_whose_terminal_exits_is_reported_when_its_window_goes() {
    let (mut h, host) = recorded();
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let t = h.r.connections.terms_of(w(1))[0];
    // A second tab keeps the workspace once `t` exits.
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    h.msg(needed(t, PATH), at(0));
    assert_eq!(consents(&h.sent(1)).len(), 1, "window 1 is asked");

    exits(&mut h, t);
    assert_eq!(host.dropped(), [], "window 1 may still answer");
    h.msg(RouterMsg::ClientGone(w(1)), at(1));
    assert_eq!(host.dropped(), [claude_dropped()]);
    assert_eq!(h.r.agents.take_held(t), [], "never held again");
}

/// A window answering after the question's terminal exited: the answer reaches the host, which is never told the
/// question was dropped, so an Add still writes.
#[test]
fn an_answer_after_the_terminal_exits_reaches_the_host_undropped() {
    let (mut h, host) = recorded();
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let t = h.r.connections.terms_of(w(1))[0];
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    h.msg(needed(t, PATH), at(0));
    exits(&mut h, t);
    answer(&mut h, 1, "claude-code", ConsentChoice::Add);
    h.msg(RouterMsg::ClientGone(w(1)), at(1));
    let cmds: Vec<AgentCmd> = host
        .take()
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                AgentCmd::Consent { .. } | AgentCmd::ConsentDropped { .. }
            )
        })
        .collect();
    assert_eq!(
        cmds,
        [AgentCmd::Consent {
            adapter: AdapterId::new("claude-code").expect("adapter id"),
            choice: witty_core::ConsentChoiceCore::Add,
        }]
    );
}

/// The router keeps one request per adapter, the latest: a newer one for another terminal replaces it, so the
/// first terminal's exit drops nothing and tells the host nothing (the host's question is still open, now for the
/// second terminal); the second terminal's exit does.
#[test]
fn a_question_moved_to_another_terminal_is_not_dropped_with_the_first() {
    let (mut h, host) = recorded();
    let (t, u) = detached_pair(&mut h);
    h.msg(needed(t, PATH), at(0));
    h.msg(needed(u, NEWER), at(0));

    exits(&mut h, t);
    assert_eq!(host.dropped(), [], "u still holds claude-code's question");
    exits(&mut h, u);
    assert_eq!(host.dropped(), [claude_dropped()]);
}

/// A question the host asked for a terminal that ended before the router saw the request (the host's `offer` raced
/// the terminal's end): nothing can show it, so the router tells the host it was dropped. The host asks once per
/// adapter while a question is pending, so the late request is always its current one.
#[test]
fn a_question_arriving_after_its_terminal_ended_is_reported_dropped() {
    let (mut h, host) = recorded();
    let (t, _) = detached_pair(&mut h);
    exits(&mut h, t);
    assert_eq!(host.dropped(), [], "nothing held for t");

    h.msg(needed(t, PATH), at(2));
    assert_eq!(host.dropped(), [claude_dropped()]);
    assert_eq!(h.r.agents.take_held(t), [], "never held");
}

#[test]
fn no_agents_meets_the_agent_service_contract() {
    let dir = tempfile::tempdir().unwrap();
    agent_service_conformance(&crate::NoAgents, dir.path(), &ExpectedService::default());
}

#[test]
fn the_command_recorder_meets_the_agent_service_contract() {
    let dir = tempfile::tempdir().unwrap();
    let recorder = Recorder::default();
    let sent = agent_service_conformance(
        &recorder,
        dir.path(),
        &ExpectedService {
            resume: Some(vec!["claude".into(), "--resume=s-42".into()]),
            restart: Some(vec!["again".into(), "s-42".into()]),
            ..ExpectedService::default()
        },
    );
    assert_eq!(recorder.take(), sent);
}

#[test]
fn recently_closed_remembers_an_agent_after_it_returns_to_the_shell() {
    let (mut h, _) = recorded();
    let (terminal, _) = detached_pair(&mut h);
    let session = AgentSessionId::new("s-42").unwrap();
    for ev in [
        AgentEvent::Detected {
            icon: None,
            terminal,
            adapter: AdapterId::new("claude-code").unwrap(),
            name: "Claude Code".into(),
        },
        AgentEvent::Session {
            terminal,
            session: session.clone(),
        },
        AgentEvent::Title {
            terminal,
            title: "Fix the build".into(),
        },
        AgentEvent::Ended { terminal },
    ] {
        h.msg(RouterMsg::Agent(ev), at(0));
    }
    assert!(h.r.model.terminal(terminal).unwrap().detected.is_none());
    exits(&mut h, terminal);
    let rec = &h.r.model.recently_closed()[0];
    assert_eq!(rec.title, "Claude Code · Fix the build");
    assert_eq!(rec.agent.as_ref().unwrap().session, session);
    assert_eq!(rec.last_command, None);
    let id = rec.id;
    h.attach(2, AttachTo::Default);
    let before = h.r.connections.terms_of(w(2)).clone();
    h.from(
        2,
        ClientMsg::ReopenClosed {
            session: id.into(),
            rerun: false,
            launch: None,
        },
        at(2),
    );
    let reopened =
        *h.r.connections
            .terms_of(w(2))
            .iter()
            .find(|t| !before.contains(t))
            .unwrap();
    assert_eq!(
        h.r.model.terminal(reopened).unwrap().held.as_deref(),
        Some("claude --resume=s-42")
    );
    assert_eq!(h.terminal(reopened).take_written(), b"");
}
