//! Messages between agents through an upgrade (ADR-0022, ADR-0055): the older server and the new one both run here, on
//! one state folder and one control socket, and nothing that an agent sent or its user decided is lost between them.

mod setups;

use super::*;
use std::sync::Mutex;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_agents::{
    Ancestor, Ancestors, Caller, ControlClient, ControlReply, ControlRequest, MessageRow,
};
use witty_core::messaging::{AgentProcess, SavedMailbox};
use witty_core::{AdapterId, AgentEvent, AgentSessionId, AgentSink, CallerId, MailboxStore};
use witty_persist::JsonMailboxStore;
use witty_server::{AgentEvents, Orphan, TakeIncomplete, Upgrade};

use self::setups::{Noted, Steps};

const CLAUDE: &str = "claude-code";

/// Longer than an answer can take that no person gave.
const A_PERSON: Duration = Duration::from_millis(150);

/// A Claude Code in terminal `terminal`.
#[derive(Clone, Copy)]
struct Who {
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
        Caller {
            adapter: CLAUDE.to_owned(),
            terminal: Some(self.terminal),
            thread: None,
        }
    }
}

/// The control socket both servers serve in turn, and the agent process each next connection to it belongs to.
struct Control {
    dir: tempfile::TempDir,
    peers: Sender<AgentProcess>,
    next: Receiver<AgentProcess>,
    /// What the servers ask of their agent hosts.
    steps: Arc<Steps>,
}

impl Control {
    fn new() -> Self {
        let (peers, next) = unbounded();
        Self {
            dir: tempfile::tempdir().expect("control folder"),
            peers,
            next,
            steps: Arc::default(),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("control.sock")
    }

    fn ancestors(&self) -> Ancestors {
        let next = self.next.clone();
        Arc::new(move |_| {
            let process = next.try_recv().expect("a peer for this connection");
            let name = "agent".to_owned();
            vec![Ancestor { process, name }]
        })
    }

    /// Has `cfg` serve this socket with the real agent host, its hook socket at `hooks`.
    fn serve(&self, cfg: &mut ServerConfig, state: &Path, hooks: Option<PathBuf>) -> AgentEvents {
        // Lets go of the hook socket of the host before it.
        cfg.agents = Arc::new(NoAgents);
        let who = if hooks.is_some() { "old" } else { "new" };
        let host = AgentHost::start(
            Vec::new(),
            Box::new(JsonConsentStore::new(state)),
            hooks,
            Arc::new(cfg.inbox.agent_events()),
            Box::new(SystemProcesses::default()),
            AgentHostConfig::default(),
            HostMessaging {
                ancestors: self.ancestors(),
                ..HostMessaging::off()
            },
        )
        .expect("the agent host");
        let steps = self.steps.clone();
        cfg.agents = Arc::new(Noted { who, host, steps });
        cfg.control_socket = Some(self.path());
        let events = cfg.inbox.agent_events();
        events.event(AgentEvent::Messaging {
            adapter: AdapterId::new(CLAUDE).expect("adapter id"),
            name: "Claude Code".to_owned(),
            on: true,
            change: None,
            caller: CallerId::Terminal,
            waits: true,
        });
        events
    }

    /// Sends `request` from a process of `who`, to whichever server answers first.
    fn request(&self, who: Who, request: &ControlRequest) -> ControlClient {
        self.peers.send(who.process()).expect("kept");
        let mut c = ControlClient::connect(&self.path(), LIVENESS).expect("connect");
        c.send(request).expect("send");
        c
    }

    fn ask(&self, who: Who, request: &ControlRequest) -> ControlReply {
        recv(&mut self.request(who, request)).expect("a reply")
    }

    fn send(&self, from: Who, text: &str) -> ControlReply {
        let request = ControlRequest::Send {
            caller: from.caller(),
            to: "Price API".to_owned(),
            text: text.to_owned(),
        };
        self.ask(from, &request)
    }

    fn sent(&self, from: Who, text: &str) {
        let reply = self.send(from, text);
        assert!(matches!(reply, ControlReply::Sent { .. }), "{reply:?}");
    }

    fn read(&self, who: Who) -> Vec<MessageRow> {
        let caller = who.caller();
        match self.ask(who, &ControlRequest::Read { caller }) {
            ControlReply::Messages { messages, .. } => messages,
            other => panic!("no messages: {other:?}"),
        }
    }

    fn wait(&self, who: Who, reconnecting: bool) -> ControlClient {
        let request = ControlRequest::Wait {
            caller: who.caller(),
            reconnecting,
        };
        self.request(who, &request)
    }
}

/// The next reply; the connection is cut when none comes.
fn recv(c: &mut ControlClient) -> std::io::Result<ControlReply> {
    let closer = c.closer();
    let (done, waiting) = crossbeam_channel::bounded::<()>(0);
    let guard = std::thread::spawn(move || {
        if waiting.recv_timeout(LIVENESS) == Err(crossbeam_channel::RecvTimeoutError::Timeout) {
            closer.close();
        }
    });
    let reply = c.recv();
    drop(done);
    guard.join().expect("the guard");
    reply
}

fn code(reply: ControlReply) -> String {
    match reply {
        ControlReply::Error { code, .. } => code,
        other => panic!("no error: {other:?}"),
    }
}

/// The host finds `who`, titled `title`.
fn detect(events: &AgentEvents, who: Who, title: &str) {
    let terminal = witty_core::TerminalId::from(who.terminal);
    events.event(AgentEvent::Detected {
        terminal,
        adapter: AdapterId::new(CLAUDE).expect("adapter id"),
        name: "Claude Code".to_owned(),
        icon: None,
    });
    events.event(AgentEvent::Process {
        terminal,
        process: Some(who.process()),
    });
    events.event(AgentEvent::Session {
        terminal,
        session: AgentSessionId::new(&format!("s-{}", who.pid)).expect("session id"),
    });
    events.event(AgentEvent::Title {
        terminal,
        title: title.to_owned(),
    });
}

/// The messages in a folder, telling the test when they are read.
struct Watched(JsonMailboxStore, Sender<()>);

impl MailboxStore for Watched {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        let loaded = self.0.load();
        let _ = self.1.send(());
        loaded
    }
    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        self.0.save(mailbox)
    }
}

/// What happens to the saves of the older server from some point on.
#[derive(Clone)]
enum Saves {
    Work,
    Fail,
    /// They take until the sender is gone, and then fail.
    Hang(Receiver<()>),
}

/// The store of the older server, which saves as the test says.
struct Faulty(Box<dyn MailboxStore>, Arc<Mutex<Saves>>);

impl MailboxStore for Faulty {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        self.0.load()
    }
    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        let saves = self.1.lock().expect("saves").clone();
        match saves {
            Saves::Work => return self.0.save(mailbox),
            Saves::Fail => {}
            Saves::Hang(until) => drop(until.recv()),
        }
        Err(StoreError::Io {
            action: "write",
            path: "agent-messages.json".to_owned(),
            source: std::io::Error::other("no space left").into(),
        })
    }
}

/// Hands the new server the terminals of the older one, on stand-in descriptors.
struct Hands(Mutex<Vec<Orphan>>);

impl TerminalKeeper for Hands {
    fn register(&self, _: witty_core::TerminalId, _: u32, _: (OwnedFd, OwnedFd)) {}
    fn close(&self, _: witty_core::TerminalId) {}
    fn take_orphans(&self) -> TakenOrphans {
        TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }
    fn keeps(&self) -> bool {
        true
    }
    fn take_terminals(&self, _: u32) -> Result<Vec<Orphan>, TakeIncomplete> {
        Ok(std::mem::take(&mut *self.0.lock().expect("terminals")))
    }
}

/// An older server with two agents, "Dashboards" and "Price API".
struct Pair {
    older: Older,
    control: Control,
    a: Who,
    b: Who,
    /// What happens to the older server's saves of the messages.
    saves: Arc<Mutex<Saves>>,
    windows: [TestClient; 2],
}

fn pair() -> Pair {
    let control = Control::new();
    let mut events = None;
    let saves = Arc::new(Mutex::new(Saves::Work));
    let older = Older::start_with(LIVENESS, |cfg| {
        let state = control.dir.path();
        events = Some(control.serve(cfg, state, Some(state.join("hooks.sock"))));
        let store = std::mem::replace(&mut cfg.mailbox, ServerConfig::for_tests().mailbox);
        cfg.mailbox = Box::new(Faulty(store, saves.clone()));
    });
    let events = events.expect("the sink");
    let mut first = older.server.connect();
    let (terminal, _) = first_terminal(&mut first);
    let a = Who { terminal, pid: 101 };
    let mut second = new_workspace(&older.server);
    let (terminal, _) = first_terminal(&mut second);
    let b = Who { terminal, pid: 102 };
    detect(&events, a, "Dashboards");
    detect(&events, b, "Price API");
    Pair {
        older,
        control,
        a,
        b,
        saves,
        windows: [first, second],
    }
}

/// The new server, started and waiting for the older one's state.
struct Newer {
    _server: TestServer,
    events: AgentEvents,
    /// Its end of the channel, which the keeper gives the older server.
    channel: Option<SeqStream>,
    _exits: Vec<Sender<Option<i32>>>,
}

impl Pair {
    /// Starts the new server, which has read the messages by the time this returns.
    fn start_newer(&self) -> Newer {
        let null = || OwnedFd::from(std::fs::File::open("/dev/null").expect("/dev/null"));
        let (terminals, exits) = [self.a, self.b]
            .map(|who| {
                let (tx, exit) = unbounded();
                let orphan = Orphan {
                    id: witty_core::TerminalId::from(who.terminal),
                    pid: who.pid,
                    master: null(),
                    pidfd: null(),
                    exit,
                };
                (orphan, tx)
            })
            .into_iter()
            .unzip();
        let state = self.older.state.path();
        let mut cfg = ServerConfig::for_tests();
        cfg.keeper = Arc::new(Hands(Mutex::new(terminals)));
        cfg.layouts = Box::new(JsonLayoutStore::new(state));
        cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
        cfg.intervals.takeover_wait = LIVENESS;
        let (read, was_read) = unbounded();
        cfg.mailbox = Box::new(Watched(JsonMailboxStore::new(state), read));
        let events = self.control.serve(&mut cfg, state, None);
        let (channel, ours) = seq_pair().expect("pair");
        let upgrade = Upgrade {
            channel: ours,
            old: std::process::id(),
            bind_own: Box::new(|| Err("the listeners are handed over".to_owned())),
            install_integration: Box::new(|| None),
            fail_at: None,
            speaks: TAKEOVER_PROTO,
        };
        let server = TestServer::taking_over(&self.older.server.sock, state, cfg, upgrade);
        was_read.recv_timeout(LIVENESS).expect("the messages read");
        Newer {
            _server: server,
            events,
            channel: Some(channel),
            _exits: exits,
        }
    }

    /// The older server hands itself over to `newer`, whose agent host then finds the agents again.
    fn upgrade(&mut self, newer: Newer) -> Newer {
        let newer = self.hand_over(newer);
        self.find_again(&newer);
        newer
    }

    /// The older server hands itself over to `newer`, whose agent host has found no agent yet.
    fn hand_over(&mut self, mut newer: Newer) -> Newer {
        let channel = newer.channel.take().expect("one upgrade");
        self.older
            .keeper
            .handoff_requested(NEW_CLIENT.as_bytes().to_vec(), OwnedFd::from(channel));
        let served = self.older.server.wait_result().expect("served");
        assert_eq!(served, Served::HandedOver);
        newer
    }

    fn find_again(&self, newer: &Newer) {
        detect(&newer.events, self.a, "Dashboards");
        detect(&newer.events, self.b, "Price API");
    }
}

/// Nobody waits for the message in the older server. The waiter finds the new one and is told once; the message is read
/// once.
#[test]
fn a_waiter_gets_a_message_sent_before_the_upgrade_once() {
    let mut pair = pair();
    let (a, b) = (pair.a, pair.b);
    let mut cut_off = pair.control.wait(a, false);
    pair.control.sent(a, "the north gate is open");
    let newer = pair.start_newer();
    let _newer = pair.upgrade(newer);
    // The older server's waiters notice, so that they can connect to the new one.
    match recv(&mut cut_off) {
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof),
        Ok(reply) => assert_eq!(code(reply), "restarting"),
    }

    let mut waiter = pair.control.wait(b, true);
    let told = recv(&mut waiter).expect("a notice");
    assert!(matches!(told, ControlReply::Notice { .. }), "{told:?}");
    let got = pair.control.read(b);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].text, "the north gate is open");
    assert_eq!(got[0].from, "Dashboards");
    assert_eq!(pair.control.read(b), []);
}

/// The new server reads the messages as it starts, and the older one goes on for a while: what an agent sends and what
/// its user decides until the handoff counts.
#[test]
fn a_message_and_a_no_after_the_new_server_started_are_kept() {
    let mut pair = pair();
    let (a, b) = (pair.a, pair.b);
    let newer = pair.start_newer();
    for n in 0..6 {
        pair.control.sent(a, &format!("message {n}"));
    }
    let to = "Price API".to_owned();
    let caller = a.caller();
    let text = "one more".to_owned();
    let request = ControlRequest::Send { caller, to, text };
    let mut asks = pair.control.request(a, &request);
    let asked = recv(&mut asks).expect("a question");
    assert!(matches!(asked, ControlReply::Ask { .. }), "{asked:?}");
    std::thread::sleep(A_PERSON);
    let action = "decline".to_owned();
    asks.send(&ControlRequest::Answer { action })
        .expect("answer");
    assert_eq!(code(recv(&mut asks).expect("a reply")), "declined");

    let _newer = pair.upgrade(newer);
    let refused = pair.control.send(a, "again");
    assert_eq!(code(refused), "stopped");
    let texts: Vec<String> = pair.control.read(b).into_iter().map(|m| m.text).collect();
    let sent: Vec<String> = (0..6).map(|n| format!("message {n}")).collect();
    assert_eq!(texts, sent);
}

/// The first message was saved, and `saves` is what happens from then on: what `a` gets for its next message, in the new
/// server.
fn after_an_upgrade_in_which(saves: Saves) -> ControlReply {
    let mut pair = pair();
    let a = pair.a;
    pair.control.sent(a, "the north gate is open");
    let file = JsonMailboxStore::new(pair.older.state.path());
    poll_until("the message on disk", || {
        file.load().is_ok_and(|m| m.messages.len() == 1)
    });
    *pair.saves.lock().expect("saves") = saves;
    let newer = pair.start_newer();
    let _newer = pair.upgrade(newer);
    pair.control.send(a, "the south gate too")
}

#[test]
fn an_upgrade_asks_nobody_early() {
    let reply = after_an_upgrade_in_which(Saves::Work);
    assert!(matches!(reply, ControlReply::Sent { .. }), "{reply:?}");
}

/// The new server can read the messages, but not the older one's last save, which a No of the user may be in.
#[test]
fn a_last_save_that_failed_makes_every_pair_ask() {
    let reply = after_an_upgrade_in_which(Saves::Fail);
    assert!(matches!(reply, ControlReply::Ask { .. }), "{reply:?}");
}

/// The older server lets go before its last save is done.
#[test]
fn a_last_save_that_takes_too_long_makes_every_pair_ask() {
    let (_hangs, until) = unbounded();
    let reply = after_an_upgrade_in_which(Saves::Hang(until));
    assert!(matches!(reply, ControlReply::Ask { .. }), "{reply:?}");
}

/// The new server serves the control socket before its agent host has found the agents: a call that comes that early is
/// told to come again, and a waiter is kept.
#[test]
fn an_agent_that_the_new_server_did_not_find_yet_may_try_again() {
    let mut pair = pair();
    let (a, b) = (pair.a, pair.b);
    pair.control.sent(a, "the north gate is open");
    let newer = pair.start_newer();
    let newer = pair.hand_over(newer);
    assert_eq!(code(pair.control.send(a, "too early")), "not_seen");
    let mut waiter = pair.control.wait(b, true);
    pair.find_again(&newer);
    let told = recv(&mut waiter).expect("a notice");
    assert!(matches!(told, ControlReply::Notice { .. }), "{told:?}");
    pair.control.sent(a, "again");
    let texts: Vec<String> = pair.control.read(b).into_iter().map(|m| m.text).collect();
    assert_eq!(texts, ["the north gate is open", "again"]);
}

/// The new server says no: the older one serves on, its control socket and its messages with it.
#[test]
fn an_aborted_upgrade_leaves_the_messages_as_they_were() {
    let pair = pair();
    let (a, b) = (pair.a, pair.b);
    pair.control.sent(a, "the north gate is open");
    let mut peer = pair.older.request();
    let _state = peer.take_state();
    let caller = b.caller();
    let refused = pair.control.ask(b, &ControlRequest::Read { caller });
    assert_eq!(code(refused), "restarting");
    abort(&peer);
    poll_until("the older server serves", || {
        let caller = a.caller();
        let list = pair.control.ask(a, &ControlRequest::List { caller });
        matches!(list, ControlReply::Agents { .. })
    });
    assert_eq!(pair.control.read(b).len(), 1);
}
