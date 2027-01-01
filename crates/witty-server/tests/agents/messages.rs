//! Messages between agents, through a real control socket: who may call, what they see, and what a restart keeps. What
//! depends on the clock (the hold after a key, the question at the limit) is in the router's own tests.

use std::path::Path;
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_agents::{
    AgentCmd, AgentRow, Ancestor, Caller, ControlClient, ControlListener, ControlReply,
    ControlRequest, MessageRow,
};
use witty_core::messaging::AgentProcess;
use witty_core::{AdapterId, AgentEvent, AgentSessionId, CallerId, WakeId};
use witty_pty::testing::ScriptedSpawner;
use witty_server::{AgentEvents, ServerConfig};

use super::common::{LIVENESS, TestClient, TestServer, attach, script};
use super::support::{FakeAgents, id};

const CLAUDE: &str = "claude-code";
const CODEX: &str = "codex";

/// An agent in terminal `terminal`; its session is named after `pid`.
#[derive(Clone, Copy)]
struct Who {
    adapter: &'static str,
    terminal: u64,
    pid: u32,
}

impl Who {
    fn process(self) -> AgentProcess {
        AgentProcess {
            pid: self.pid,
            start_ticks: 7,
        }
    }

    fn caller(self) -> Caller {
        let codex = self.adapter == CODEX;
        Caller {
            adapter: self.adapter.to_owned(),
            terminal: (!codex).then_some(self.terminal),
            thread: codex.then(|| format!("s-{}", self.pid)),
        }
    }
}

/// A server whose control socket is served, with a fake agent host.
struct Rig {
    server: TestServer,
    spawner: Arc<ScriptedSpawner>,
    events: AgentEvents,
    cmds: Receiver<AgentCmd>,
    /// The agent process each next connection belongs to.
    peers: Sender<AgentProcess>,
    dir: tempfile::TempDir,
    _plans: Receiver<(AdapterId, witty_core::LaunchRequest)>,
    _listener: ControlListener,
}

fn event_of(adapter: &str, on: bool) -> AgentEvent {
    AgentEvent::Messaging {
        adapter: AdapterId::new(adapter).expect("adapter id"),
        name: adapter.to_owned(),
        on,
        change: None,
        caller: if adapter == CODEX {
            CallerId::Session
        } else {
            CallerId::Terminal
        },
        waits: adapter != CODEX,
    }
}

impl Rig {
    /// With messages on for Claude Code and Codex.
    fn start() -> Self {
        Self::with(TestServer::scripted_with)
    }

    fn on(state: &Path) -> Self {
        Self::with(|tweak| TestServer::scripted_in(state, tweak))
    }

    fn with(
        start: impl FnOnce(Box<dyn FnOnce(&mut ServerConfig)>) -> (TestServer, Arc<ScriptedSpawner>),
    ) -> Self {
        let (cmd_tx, cmds) = unbounded();
        let (plan_tx, plans) = unbounded();
        let (sinks_tx, sinks) = unbounded();
        let (server, spawner) = start(Box::new(move |c| {
            c.agents = Arc::new(FakeAgents {
                cmds: cmd_tx,
                plans: plan_tx,
                plan: None,
            });
            sinks_tx
                .send((c.inbox.agent_events(), c.inbox.control_sink()))
                .expect("the test waits");
        }));
        let (events, control) = sinks.recv().expect("the sinks");
        let dir = tempfile::tempdir().expect("control folder");
        let (peers, next) = unbounded::<AgentProcess>();
        let listener = ControlListener::start(
            &dir.path().join("control.sock"),
            Arc::new(move |_| {
                let process = next.try_recv().expect("a peer for this connection");
                let name = "agent".to_owned();
                vec![Ancestor { process, name }]
            }),
            Arc::new(control),
        )
        .expect("control socket");
        let rig = Self {
            server,
            spawner,
            events,
            cmds,
            peers,
            dir,
            _plans: plans,
            _listener: listener,
        };
        rig.inject(event_of(CLAUDE, true));
        rig.inject(event_of(CODEX, true));
        rig
    }

    fn inject(&self, ev: AgentEvent) {
        witty_core::AgentSink::event(&self.events, ev);
    }

    /// The host finds `who`, titled `title`.
    fn detect(&self, who: Who, title: &str) {
        let terminal = id(who.terminal);
        self.inject(AgentEvent::Detected {
            terminal,
            adapter: AdapterId::new(who.adapter).expect("adapter id"),
            name: who.adapter.to_owned(),
            icon: None,
        });
        self.inject(AgentEvent::Process {
            terminal,
            process: Some(who.process()),
        });
        self.inject(AgentEvent::Session {
            terminal,
            session: AgentSessionId::new(&format!("s-{}", who.pid)).expect("session id"),
        });
        self.inject(AgentEvent::Title {
            terminal,
            title: title.to_owned(),
        });
    }

    /// Attaches a window and puts an agent in its terminal.
    fn agent(&self, adapter: &'static str, pid: u32, title: &str) -> (TestClient, Who) {
        let (c, terminal) = attach(&self.server);
        let who = Who {
            adapter,
            terminal,
            pid,
        };
        self.detect(who, title);
        (c, who)
    }

    /// `request`, from a process that belongs to the agent process of `who`.
    fn ask(&self, who: Who, request: &ControlRequest) -> ControlReply {
        self.peers.send(who.process()).expect("the listener runs");
        let path = self.dir.path().join("control.sock");
        let mut c = ControlClient::connect(&path, LIVENESS).expect("connect");
        c.send(request).expect("send");
        // A reply that never comes ends the wait, and fails the test, instead of holding it.
        let closer = c.closer();
        let (done, waiting) = crossbeam_channel::bounded::<()>(0);
        let guard = thread::spawn(move || {
            if let Err(crossbeam_channel::RecvTimeoutError::Timeout) =
                waiting.recv_timeout(LIVENESS)
            {
                closer.close();
            }
        });
        let reply = c.recv().expect("a reply");
        drop(done);
        guard.join().expect("the guard");
        reply
    }

    fn list(&self, caller: Caller, who: Who) -> Vec<AgentRow> {
        match self.ask(who, &ControlRequest::List { caller }) {
            ControlReply::Agents { agents } => agents,
            other => panic!("no list: {other:?}"),
        }
    }

    fn read(&self, who: Who) -> Vec<MessageRow> {
        let caller = who.caller();
        match self.ask(who, &ControlRequest::Read { caller }) {
            ControlReply::Messages { messages, .. } => messages,
            other => panic!("no messages: {other:?}"),
        }
    }

    fn send(&self, from: Who, to: &str, text: &str) {
        let request = ControlRequest::Send {
            caller: from.caller(),
            to: to.to_owned(),
            text: text.to_owned(),
        };
        let reply = self.ask(from, &request);
        assert!(matches!(reply, ControlReply::Sent { .. }), "{reply:?}");
    }
}

fn code(reply: ControlReply) -> String {
    match reply {
        ControlReply::Error { code, .. } => code,
        other => panic!("no error: {other:?}"),
    }
}

#[test]
fn an_agent_lists_sends_and_reads() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, b) = rig.agent(CODEX, 102, "Price API");
    let rows = rig.list(a.caller(), a);
    assert_eq!(rows.len(), 1, "the caller is left out: {rows:?}");
    let row = &rows[0];
    assert_eq!(
        (row.name.as_str(), row.agent.as_str()),
        ("Price API", CODEX)
    );
    assert!(row.can_receive && row.reason.is_none(), "{row:?}");
    assert!(!row.workspace.is_empty() && !row.status.is_empty());
    rig.send(a, &row.id, "the north gate is open");
    let got = rig.read(b);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].text, "the north gate is open");
    assert_eq!(
        (got[0].from.as_str(), got[0].agent.as_str()),
        ("Dashboards", CLAUDE)
    );
    assert!(!got[0].from_user);
    assert!(got[0].sent_at.ends_with('Z'), "{}", got[0].sent_at);
    assert_eq!(rig.read(b), [], "read once");
    // The reply finds its way by the message's id.
    let reply = ControlRequest::Reply {
        caller: b.caller(),
        message_id: got[0].id.clone(),
        text: "thanks".to_owned(),
    };
    assert!(matches!(rig.ask(b, &reply), ControlReply::Sent { .. }));
    assert_eq!(rig.read(a)[0].text, "thanks");
}

#[test]
fn a_codex_caller_is_found_by_its_thread_and_never_by_the_environment() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CODEX, 101, "Dashboards");
    let (_b, b) = rig.agent(CODEX, 102, "Price API");
    // The process that calls can have the environment of another tab.
    let caller = Caller {
        terminal: Some(b.terminal),
        ..a.caller()
    };
    let rows = rig.list(caller, b);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Price API", "it is the agent of its thread");
    for thread in [Some("s-999".to_owned()), None] {
        let caller = Caller {
            thread,
            terminal: Some(a.terminal),
            ..a.caller()
        };
        let refused = rig.ask(a, &ControlRequest::List { caller });
        assert_eq!(code(refused), "unknown_session");
    }
}

#[test]
fn a_claude_caller_must_be_the_terminals_agent() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, b) = rig.agent(CLAUDE, 102, "Price API");
    rig.send(a, "Price API", "hello");
    // An agent that the terminal's agent started: the environment names the same terminal.
    let nested = Who { pid: 999, ..b };
    let caller = b.caller();
    let refused = rig.ask(nested, &ControlRequest::Read { caller });
    assert_eq!(code(refused), "not_the_agent");
    assert_eq!(rig.read(b).len(), 1, "nothing was marked read");
}

#[test]
fn a_message_reaches_the_agent_host_as_a_wake() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, b) = rig.agent(CODEX, 102, "Price API");
    rig.send(a, "Price API", "hello");
    let wake = AgentCmd::Wake {
        terminal: id(b.terminal),
        session: AgentSessionId::new("s-102").expect("session id"),
        wake: WakeId::from(1),
    };
    loop {
        let cmd = rig.cmds.recv_timeout(LIVENESS).expect("a wake");
        if cmd == wake {
            break;
        }
        assert!(!matches!(cmd, AgentCmd::Wake { .. }), "{cmd:?}");
    }
}

#[test]
fn a_kind_that_is_off_is_not_listed_and_cannot_call() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, b) = rig.agent(CODEX, 102, "Price API");
    rig.inject(event_of(CODEX, false));
    assert_eq!(rig.list(a.caller(), a), []);
    let caller = b.caller();
    let refused = rig.ask(b, &ControlRequest::List { caller });
    assert_eq!(code(refused), "kind_off");
}

#[test]
fn an_agent_without_messages_is_listed_with_its_reason() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, _) = rig.agent("generic", 102, "Price API");
    let rows = rig.list(a.caller(), a);
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].can_receive);
    assert!(rows[0].reason.is_some());
    let request = ControlRequest::Send {
        caller: a.caller(),
        to: rows[0].id.clone(),
        text: "hello".to_owned(),
    };
    assert_eq!(code(rig.ask(a, &request)), "cannot_receive");
}

/// The server ends as on a logout; the next one restores the layouts, and the agent's session comes back in it.
#[test]
fn messages_survive_a_restart_of_the_server() {
    let state = tempfile::tempdir().expect("state");
    let mut rig = Rig::on(state.path());
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, b) = rig.agent(CLAUDE, 102, "Price API");
    rig.send(a, "Price API", "the north gate is open");
    rig.server.stop();
    rig.server.wait_exit();
    drop(rig);

    let rig = Rig::on(state.path());
    let (_c, terminal) = attach(&rig.server);
    let back = Who { terminal, ..b };
    // A new process of the same session.
    let process = AgentProcess {
        pid: 202,
        start_ticks: 9,
    };
    let terminal = id(back.terminal);
    rig.inject(AgentEvent::Detected {
        terminal,
        adapter: AdapterId::new(CLAUDE).expect("adapter id"),
        name: "Claude Code".to_owned(),
        icon: None,
    });
    rig.inject(AgentEvent::Process {
        terminal,
        process: Some(process),
    });
    rig.inject(AgentEvent::Session {
        terminal,
        session: AgentSessionId::new("s-102").expect("session id"),
    });
    rig.peers.send(process).expect("the listener runs");
    let path = rig.dir.path().join("control.sock");
    let mut c = ControlClient::connect(&path, LIVENESS).expect("connect");
    let caller = back.caller();
    c.send(&ControlRequest::Read { caller }).expect("send");
    let ControlReply::Messages { messages, .. } = c.recv().expect("a reply") else {
        panic!("no messages")
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text, "the north gate is open");
    assert_eq!(messages[0].from, "Dashboards");
}

/// A new server gives out the ids of terminals again. Another agent in one of them is not a new session of the agent
/// that was saved with it, whose mail waits.
#[test]
fn a_reused_terminal_id_does_not_fail_saved_mail() {
    let state = tempfile::tempdir().expect("state");
    let mut rig = Rig::on(state.path());
    let (_a, a) = rig.agent(CODEX, 101, "Dashboards");
    let (_b, b) = rig.agent(CODEX, 102, "Price API");
    rig.send(a, "Price API", "the north gate is open");
    rig.server.stop();
    rig.server.wait_exit();
    drop(rig);

    let rig = Rig::on(state.path());
    let (_c, first) = attach(&rig.server);
    let (_d, second) = attach(&rig.server);
    let mut terminals = [first, second];
    terminals.sort_by_key(|t| *t != b.terminal);
    let [reused, other] = terminals;
    assert_eq!(reused, b.terminal, "the ids start again");
    let stranger = Who {
        terminal: reused,
        pid: 901,
        ..b
    };
    rig.detect(stranger, "Tags");
    let back = Who {
        terminal: other,
        ..b
    };
    rig.detect(back, "Price API");
    let got = rig.read(back);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].text, "the north gate is open");
}

/// The loop itself wakes when a connection with an open question ends: the next message asks again.
#[test]
fn a_dropped_connection_withdraws_the_question() {
    let rig = Rig::start();
    let (_a, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, _) = rig.agent(CLAUDE, 102, "Price API");
    for _ in 0..6 {
        rig.send(a, "Price API", "hello");
    }
    let request = ControlRequest::Send {
        caller: a.caller(),
        to: "Price API".to_owned(),
        text: "hello".to_owned(),
    };
    // `ask` drops its connection with the question open.
    assert!(matches!(rig.ask(a, &request), ControlReply::Ask { .. }));
    // Until the server sees that end, the pair is asking already.
    super::common::poll_until("the question withdrawn", || match rig.ask(a, &request) {
        ControlReply::Ask { .. } => true,
        other => {
            assert_eq!(code(other), "already_asking");
            false
        }
    });
}

/// What a program prints is never the user: the count stands, whatever it writes.
#[test]
fn an_agent_cannot_reset_the_count() {
    let rig = Rig::start();
    let (mut c, a) = rig.agent(CLAUDE, 101, "Dashboards");
    let (_b, _) = rig.agent(CLAUDE, 102, "Price API");
    for _ in 0..6 {
        rig.send(a, "Price API", "hello");
    }
    let program = script(&rig.spawner, a.terminal);
    program.output(b"\x1b]0;Dashboards\x07\x1b]9;done\x07\x1b[200~yes\r\x1b[201~\r\n");
    c.sync();
    let request = ControlRequest::Send {
        caller: a.caller(),
        to: "Price API".to_owned(),
        text: "hello".to_owned(),
    };
    assert!(matches!(rig.ask(a, &request), ControlReply::Ask { .. }));
}
