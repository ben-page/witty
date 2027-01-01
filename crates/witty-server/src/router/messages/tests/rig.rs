//! A router driven turn by turn, a control socket it answers, and the agents the tests put in its terminals.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use parking_lot::Mutex;
use witty_agents::{
    AgentCmd, AgentRow, Ancestor, Caller, ControlCall, ControlClient, ControlListener,
    ControlReply, ControlRequest, MessageRow, ReplySender,
};
use witty_core::messaging::{AgentProcess, SavedMailbox};
use witty_core::{
    AdapterId, AgentEvent, AgentSessionId, CallerId, MailboxStore, StoreError, TerminalId, WindowId,
};
use witty_protocol::{AttachTo, ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName};

use crate::ServerConfig;
use crate::router::agents::tests::Recorder;
use crate::router::test_support::{self, LIVENESS, RouterHarness};
use crate::router::{ControlEvents, Moment, RouterMsg};

pub(super) const CLAUDE: &str = "claude-code";
pub(super) const CODEX: &str = "codex";

pub(super) fn at(ms: u64) -> Moment {
    RouterHarness::at(ms)
}

/// Keeps the last mailbox saved, and gives it back.
#[derive(Clone, Default)]
pub(super) struct Kept(pub(super) Arc<Mutex<Vec<SavedMailbox>>>);

impl MailboxStore for Kept {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        Ok(self.0.lock().last().cloned().unwrap_or_default())
    }

    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        self.0.lock().push(mailbox.clone());
        Ok(())
    }
}

/// An agent of the tests: window `window`'s only terminal, its process and its session.
#[derive(Clone, Copy, Debug)]
pub(super) struct Who {
    pub(super) adapter: &'static str,
    pub(super) window: u64,
    pub(super) terminal: TerminalId,
    pub(super) pid: u32,
}

impl Who {
    pub(super) fn process(self) -> AgentProcess {
        AgentProcess {
            pid: self.pid,
            start_ticks: 7,
        }
    }

    pub(super) fn session(self) -> AgentSessionId {
        AgentSessionId::new(&format!("s-{}", self.pid)).expect("session id")
    }

    /// As its adapter identifies it: Claude Code by its terminal, Codex by its session.
    pub(super) fn caller(self) -> Caller {
        let codex = self.adapter == CODEX;
        Caller {
            adapter: self.adapter.to_owned(),
            terminal: (!codex).then(|| self.terminal.get()),
            thread: codex.then(|| self.session().to_string()),
        }
    }
}

pub(super) struct Rig {
    pub(super) h: RouterHarness,
    pub(super) cmds: Arc<Recorder>,
    pub(super) kept: Kept,
    /// The agent process each next connection belongs to.
    peers: Sender<AgentProcess>,
    unread: Receiver<AgentProcess>,
    dir: tempfile::TempDir,
    /// What the control socket reports to.
    pub(super) sink: Arc<ControlEvents>,
    _listener: ControlListener,
}

pub(super) fn messaging(adapter: &str, on: bool) -> AgentEvent {
    AgentEvent::Messaging {
        adapter: AdapterId::new(adapter).expect("adapter id"),
        name: if adapter == CODEX {
            "Codex"
        } else {
            "Claude Code"
        }
        .to_owned(),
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
    /// A router with messages on for Claude Code and Codex.
    pub(super) fn new() -> Self {
        Self::with(Kept::default(), |_| {})
    }

    pub(super) fn with(kept: Kept, tweak: impl FnOnce(&mut ServerConfig)) -> Self {
        let cmds = Arc::new(Recorder::default());
        let mut cfg = test_support::config();
        cfg.agents = cmds.clone();
        cfg.mailbox = Box::new(kept.clone());
        tweak(&mut cfg);
        let sink = Arc::new(cfg.inbox.control_sink());
        let dir = tempfile::tempdir().expect("control folder");
        let (peers, unread) = unbounded::<AgentProcess>();
        let next = unread.clone();
        let listener = ControlListener::start(
            &dir.path().join("control.sock"),
            Arc::new(move |_| {
                let process = next.try_recv().expect("a peer for this connection");
                let name = "agent".to_owned();
                vec![Ancestor { process, name }]
            }),
            sink.clone(),
        )
        .expect("control socket");
        let mut h = RouterHarness::new(cfg);
        // The status and busy polls stay out of these turns.
        h.next_poll = at(3_600_000).at;
        let mut rig = Self {
            h,
            cmds,
            kept,
            peers,
            unread,
            dir,
            sink,
            _listener: listener,
        };
        rig.event(messaging(CLAUDE, true));
        rig.event(messaging(CODEX, true));
        rig
    }

    /// Handles `ev` in a turn at the last turn's time.
    pub(super) fn event(&mut self, ev: AgentEvent) {
        let now = self.h.r.now;
        self.h.msg(RouterMsg::Agent(ev), now);
    }

    /// Opens window `window` on a new workspace, with no agent in its terminal yet.
    pub(super) fn open(&mut self, adapter: &'static str, window: u64) -> Who {
        let to = AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        };
        self.h.attach(window, to);
        let terminal = self.h.r.connections.terms_of(WindowId::from(window))[0];
        Who {
            adapter,
            window,
            terminal,
            pid: 100 + u32::try_from(window).expect("a small number"),
        }
    }

    /// The host finds `who`, titled `title`.
    pub(super) fn detect(&mut self, who: Who, title: &str) {
        let terminal = who.terminal;
        let name = if who.adapter == CODEX {
            "Codex"
        } else {
            "Claude Code"
        };
        self.event(AgentEvent::Detected {
            terminal,
            adapter: AdapterId::new(who.adapter).expect("adapter id"),
            name: name.to_owned(),
            icon: None,
        });
        self.process(who, Some(who.process()));
        self.event(AgentEvent::Session {
            terminal,
            session: who.session(),
        });
        self.event(AgentEvent::Title {
            terminal,
            title: title.to_owned(),
        });
    }

    pub(super) fn process(&mut self, who: Who, process: Option<AgentProcess>) {
        self.event(AgentEvent::Process {
            terminal: who.terminal,
            process,
        });
    }

    /// The host learns of `who` from its hook alone, so its process stays unknown.
    pub(super) fn detect_by_hook(&mut self, who: Who, title: &str) {
        let terminal = who.terminal;
        self.event(AgentEvent::Detected {
            terminal,
            adapter: AdapterId::new(who.adapter).expect("adapter id"),
            name: who.adapter.to_owned(),
            icon: None,
        });
        self.event(AgentEvent::Session {
            terminal,
            session: who.session(),
        });
        self.event(AgentEvent::Title {
            terminal,
            title: title.to_owned(),
        });
    }

    /// [`open`](Self::open) and [`detect`](Self::detect).
    pub(super) fn agent(&mut self, adapter: &'static str, window: u64, title: &str) -> Who {
        let who = self.open(adapter, window);
        self.detect(who, title);
        who
    }

    /// Two Claude Code agents, "Dashboards" and "Price API".
    pub(super) fn pair(&mut self) -> (Who, Who) {
        let a = self.agent(CLAUDE, 1, "Dashboards");
        (a, self.agent(CLAUDE, 2, "Price API"))
    }

    /// Sends `request` from a process of the agent process `peer`; the router handles it at `now`.
    pub(super) fn send(
        &mut self,
        peer: AgentProcess,
        request: &ControlRequest,
        now: Moment,
    ) -> ControlClient {
        let c = self.request(peer, request);
        self.arrives(now);
        assert!(self.unread.is_empty(), "the listener asked who calls");
        c
    }

    /// Sends `request` from a process of the agent process `peer`, for a later turn.
    pub(super) fn request(&self, peer: AgentProcess, request: &ControlRequest) -> ControlClient {
        self.peers.send(peer).expect("the listener runs");
        let path = self.dir.path().join("control.sock");
        let mut c = ControlClient::connect(&path, LIVENESS).expect("connect");
        c.send(request).expect("send");
        c
    }

    /// The next message from outside, which must be a call.
    pub(super) fn next_call(&self) -> ControlCall {
        match self.h.r.rx.recv_timeout(LIVENESS).expect("a message") {
            RouterMsg::Control(call) => call,
            _ => panic!("not a call"),
        }
    }

    /// `client` hangs up, and its connection, which `reply` and `gone` belong to, takes no reply any more.
    pub(super) fn hang_up(&self, client: ControlClient, reply: &ReplySender, gone: &Receiver<()>) {
        drop(client);
        let ended = gone.recv_timeout(LIVENESS);
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
        let mut taken = false;
        while reply.send(ControlReply::Replaced).is_ok() {
            taken = true;
        }
        if taken {
            // Those were lost with the connection. The report is this function's, not the test's.
            let m = self.h.r.rx.recv_timeout(LIVENESS).expect("a message");
            assert!(matches!(m, RouterMsg::ControlUndelivered(_)));
        }
    }

    /// Handles the next message from outside at `now`.
    pub(super) fn arrives(&mut self, now: Moment) {
        let m = self.h.r.rx.recv_timeout(LIVENESS).expect("a message");
        self.h.msg(m, now);
    }

    pub(super) fn ask(&mut self, who: Who, request: &ControlRequest, now: Moment) -> ControlReply {
        let mut c = self.send(who.process(), request, now);
        recv(&mut c)
    }

    /// `from` sends "hello" to `to`, by id if it knows it; the connection is kept for a question.
    pub(super) fn message(&mut self, from: Who, to: &str, now: Moment) -> ControlClient {
        let request = ControlRequest::Send {
            caller: from.caller(),
            to: to.to_owned(),
            text: "hello".to_owned(),
        };
        self.send(from.process(), &request, now)
    }

    /// The answer `action` to the question open on `c`, which arrives `after` it was asked and is handled at `now`.
    pub(super) fn answer(
        &mut self,
        c: &mut ControlClient,
        action: &str,
        after: Duration,
        now: Moment,
    ) -> ControlReply {
        let action = action.to_owned();
        c.send(&ControlRequest::Answer { action }).expect("send");
        let mut call = self.next_call();
        call.answered_after = Some(after);
        self.h.msg(RouterMsg::Control(call), now);
        recv(c)
    }

    /// The state of a message from `from` that was taken without a question.
    pub(super) fn sent(&mut self, from: Who, to: &str, now: Moment) -> String {
        match recv(&mut self.message(from, to, now)) {
            ControlReply::Sent { state, .. } => state,
            other => panic!("not sent: {other:?}"),
        }
    }

    pub(super) fn list(&mut self, who: Who) -> Vec<AgentRow> {
        let now = self.h.r.now;
        let caller = who.caller();
        match self.ask(who, &ControlRequest::List { caller }, now) {
            ControlReply::Agents { agents } => agents,
            other => panic!("no list: {other:?}"),
        }
    }

    pub(super) fn read(&mut self, who: Who) -> Vec<MessageRow> {
        let (messages, more) = self.read_part(who);
        assert!(!more, "they fit one reply");
        messages
    }

    /// What one reply brings, and whether it says that more are waiting.
    pub(super) fn read_part(&mut self, who: Who) -> (Vec<MessageRow>, bool) {
        let now = self.h.r.now;
        let caller = who.caller();
        match self.ask(who, &ControlRequest::Read { caller }, now) {
            ControlReply::Messages { messages, more } => (messages, more),
            other => panic!("no messages: {other:?}"),
        }
    }

    pub(super) fn wait(&mut self, who: Who, reconnecting: bool, now: Moment) -> ControlClient {
        let caller = who.caller();
        let request = ControlRequest::Wait {
            caller,
            reconnecting,
        };
        self.send(who.process(), &request, now)
    }

    /// The wakes asked of the agent host since the last call.
    pub(super) fn wakes(&self) -> Vec<TerminalId> {
        self.cmds
            .take()
            .into_iter()
            .filter_map(|c| match c {
                AgentCmd::Wake { terminal, .. } => Some(terminal),
                _ => None,
            })
            .collect()
    }

    /// The user presses `key` in `who`'s window.
    pub(super) fn key(&mut self, who: Who, key: KeyCode, mods: u8, now: Moment) {
        self.key_of(KeyKind::Press, who, key, mods, now);
    }

    /// The user holds or lets go of a key, as `kind` says.
    pub(super) fn key_of(&mut self, kind: KeyKind, who: Who, key: KeyCode, mods: u8, now: Moment) {
        let mut event = KeyEvent::new(key, kind);
        event.mods = mods;
        let term = who.terminal.into();
        self.h.from(who.window, ClientMsg::Key { term, event }, now);
    }

    pub(super) fn enter(&mut self, who: Who, now: Moment) {
        self.key(who, KeyCode::Named(KeyName::Enter), 0, now);
    }

    /// The mailbox as last saved, once every save asked for is made.
    pub(super) fn saved(&self) -> Option<SavedMailbox> {
        let flushed = self.h.r.persist.flushed();
        flushed.recv_timeout(LIVENESS).expect("the persist thread");
        self.kept.0.lock().last().cloned()
    }

    pub(super) fn count(&self) -> Vec<u32> {
        let mailbox = &self.h.r.messages.mailbox;
        mailbox.pairs().map(|p| p.count).collect()
    }
}

/// The next reply; the connection is cut, which fails the test, when none comes.
pub(super) fn recv(c: &mut ControlClient) -> ControlReply {
    let closer = c.closer();
    let (done, waiting) = bounded::<()>(0);
    let guard = thread::spawn(move || {
        if waiting.recv_timeout(LIVENESS) == Err(crossbeam_channel::RecvTimeoutError::Timeout) {
            closer.close();
        }
    });
    let reply = c.recv();
    drop(done);
    guard.join().expect("the guard");
    reply.expect("a reply")
}

pub(super) fn error(reply: ControlReply) -> (String, String) {
    match reply {
        ControlReply::Error { code, text } => (code, text),
        other => panic!("no error: {other:?}"),
    }
}

pub(super) fn code(reply: ControlReply) -> String {
    error(reply).0
}
