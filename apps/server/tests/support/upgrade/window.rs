//! [`Window`], a protocol client on a sandboxed server: it attaches, types, reconnects, and keeps each terminal's
//! screen and modes ([`Screen`]) from the updates it reads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use witty_platform::{PlatformError, Stream, connect_at, peer_pid};
use witty_protocol::{
    AttachTo, ClientMsg, FrameReader, LayoutNode, Modes, PROTO_VERSION, ServerMsg, TermUpdate,
    TerminalId, WireText, WorkspaceId, WorkspaceView, write_client_msg,
};

use super::{AWAIT_SERVER, LIVENESS, logs, socket};

/// The tries of [`Window::reconnect`] that reached no server that answers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Missed {
    /// Nothing listened on the socket (refused, or no socket file).
    pub refused: usize,
    /// The connection was cut before `Welcome`: before or after the window's `Hello` was written.
    pub cut: usize,
}

/// A terminal's screen as a window last saw it: each viewport row's text (trailing blanks trimmed) and the modes.
#[derive(Clone, Debug, Default)]
pub struct Screen {
    /// The rows, top first.
    pub rows: Vec<String>,
    /// The terminal's modes.
    pub modes: Modes,
}

impl Screen {
    /// Applies update `u`: a full one (or one of another height) replaces every row.
    fn apply(&mut self, u: &TermUpdate) {
        let rows = usize::from(u.rows);
        if u.full || self.rows.len() != rows {
            self.rows = vec![String::new(); rows];
        }
        for row in &u.changed {
            if let Some(slot) = self.rows.get_mut(usize::from(row.index)) {
                *slot = row.runs.iter().map(|r| r.text.as_str()).collect();
                slot.truncate(slot.trim_end().len());
            }
        }
        self.modes = u.modes;
    }

    /// Every row, one per line, for a failure message.
    pub fn text(&self) -> String {
        self.rows.join("\n")
    }
}

/// A window on a server: its messages, read on a thread, and what it saw of each terminal and its workspace.
pub struct Window {
    stream: Arc<Stream>,
    msgs: Receiver<ServerMsg>,
    /// The terminal of the first tab it was shown.
    pub first: TerminalId,
    /// The workspace it was shown last.
    pub workspace: Option<WorkspaceId>,
    /// Each terminal's screen, from the updates read so far.
    screens: RefCell<HashMap<TerminalId, Screen>>,
    /// The last workspace view read.
    shown: RefCell<Option<WorkspaceView>>,
    /// The sandbox, for the logs.
    tmp: PathBuf,
}

struct Shared(Arc<Stream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Window {
    /// Attaches to the default workspace of the server at `runtime`, and waits until it shows a tab.
    pub fn attach(runtime: &Path) -> Self {
        Self::attach_to(runtime, AttachTo::Default)
    }

    /// Attaches to `to` on the server at `runtime`, and waits until it shows a workspace with a tab.
    pub fn attach_to(runtime: &Path, to: AttachTo) -> Self {
        let mut window = Self::connect(runtime, to);
        let shown = window.wait(
            "a workspace with a tab",
            |m| matches!(m, ServerMsg::Workspace(w) if !w.tabs.is_empty()),
        );
        if let ServerMsg::Workspace(view) = shown {
            window.workspace = Some(view.id);
            window.first = view.tabs[0]
                .layout()
                .expect("terminal tab")
                .nodes
                .iter()
                .find_map(|n| match n {
                    LayoutNode::Leaf(t) => Some(*t),
                    LayoutNode::Split { .. } => None,
                })
                .expect("a tab has a terminal");
        }
        window
    }

    /// Attaches to the workspace `before` showed on the server at `runtime`, as a window relaunched after an upgrade
    /// does (`--attach-workspace`; after an upgrade that kept the layout, a plain attach waits for it), and waits until
    /// it shows a tab.
    pub fn return_to(runtime: &Path, before: &Window) -> Self {
        let shown = before.workspace.expect("the window showed a workspace");
        Self::attach_to(runtime, AttachTo::Workspace(shown))
    }

    /// Connects to the server at `runtime` and attaches to `to`.
    pub fn connect(runtime: &Path, to: AttachTo) -> Self {
        Self::on(connect_at(&socket(runtime)).expect("connect"), runtime, to)
    }

    /// A relaunched window's first connect, as witty-ui makes it after an upgrade: it connects to the server at
    /// `runtime` at once, attaching to `to`, and starts no server (`ServerStart::Never`). A connect that finds
    /// nothing listening (refused, or no socket file) is tried again, for at most [`AWAIT_SERVER`]. A connection cut
    /// before `Welcome` (one that waited in the queue of a server that handed over, cut when it exited) is tried
    /// again once, as witty-ui's `take_end` does; a second such cut fails the test. Returns the window, the pid of
    /// the server that welcomed it, and the tries that missed.
    /// Calls `on_miss` once if the first try misses, before trying again.
    pub fn reconnect(runtime: &Path, to: &AttachTo, on_miss: impl FnOnce()) -> (Self, u32, Missed) {
        let mut on_miss = Some(on_miss);
        let deadline = Instant::now() + AWAIT_SERVER;
        let mut missed = Missed::default();
        loop {
            match connect_at(&socket(runtime)) {
                Ok(stream) => {
                    // A connection the old server's exit cut before the window wrote its `Hello` is a cut as well.
                    let answer = match Self::try_on(stream, runtime, to.clone()) {
                        Ok(window) => window.msgs.recv_deadline(deadline).map(|m| (m, window)),
                        Err(e) if is_cut(&e) => Err(RecvTimeoutError::Disconnected),
                        Err(e) => panic!("send: {e}"),
                    };
                    match answer {
                        Ok((ServerMsg::Welcome { .. }, window)) => {
                            let pid = peer_pid(&window.stream).expect("the server's pid");
                            return (window, pid, missed);
                        }
                        Ok((other, _)) => panic!("the server answered Hello with {other:?}"),
                        Err(RecvTimeoutError::Disconnected) => {
                            missed.cut += 1;
                            assert!(
                                missed.cut <= 1,
                                "cut before Welcome twice: witty-ui tries such a cut again once only; {}",
                                logs(runtime.parent().expect("the sandbox"))
                            );
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                }
                Err(PlatformError::Io { source, .. })
                    if matches!(
                        source.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    ) =>
                {
                    missed.refused += 1;
                }
                Err(e) => panic!("connect: {e}"),
            }
            assert!(
                Instant::now() < deadline,
                "no server answered within {AWAIT_SERVER:?}; {}",
                logs(runtime.parent().expect("the sandbox"))
            );
            if let Some(notify) = on_miss.take() {
                notify();
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// A window on `stream`, connected to the server at `runtime`, that attaches to `to`.
    fn on(stream: Stream, runtime: &Path, to: AttachTo) -> Self {
        Self::try_on(stream, runtime, to).expect("send")
    }

    /// [`on`](Self::on), or the error writing `Hello` or `Attach` (a connection the server has already cut).
    fn try_on(stream: Stream, runtime: &Path, to: AttachTo) -> std::io::Result<Self> {
        let stream = Arc::new(stream);
        let (tx, msgs) = unbounded();
        let mut reader = FrameReader::new(Shared(Arc::clone(&stream)));
        thread::spawn(move || {
            while let Ok(Some(msg)) = reader.read_msg::<ServerMsg>() {
                if tx.send(msg).is_err() {
                    return;
                }
            }
        });
        let window = Self {
            stream,
            msgs,
            first: TerminalId(0),
            workspace: None,
            screens: RefCell::default(),
            shown: RefCell::default(),
            tmp: runtime.parent().expect("the sandbox").to_path_buf(),
        };
        write_client_msg(
            &mut &*window.stream,
            &ClientMsg::Hello {
                proto: PROTO_VERSION,
                client_version: "test".into(),
            },
        )?;
        write_client_msg(
            &mut &*window.stream,
            &ClientMsg::Attach {
                to,
                launch: None,
                env: Box::default(),
            },
        )?;
        Ok(window)
    }

    /// Types `line` and Enter into the first tab's terminal.
    pub fn type_line(&self, line: &str) {
        self.type_into(self.first, line);
    }

    /// Types `line` and Enter into terminal `term`.
    pub fn type_into(&self, term: TerminalId, line: &str) {
        self.send(&ClientMsg::Text {
            term,
            text: WireText::cut(format!("{line}\r")),
        });
    }

    /// The pid of the shell in the first tab: it writes it to `<sandbox>/<name>`.
    pub fn shell_pid(&self, name: &str) -> u32 {
        let file = self.tmp.join(name);
        self.type_line(&format!("echo $$ > '{}'", file.display()));
        let deadline = Instant::now() + LIVENESS;
        loop {
            let pid = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| t.strip_suffix('\n')?.trim().parse().ok());
            if let Some(pid) = pid {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "no pid in {}; {}",
                file.display(),
                self.log()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Every log, for a failure message.
    pub fn log(&self) -> String {
        logs(&self.tmp)
    }

    /// Sends `msg`.
    pub fn send(&self, msg: &ClientMsg) {
        write_client_msg(&mut &*self.stream, msg).expect("send");
    }

    /// Reads until a message satisfies `pred`, and returns it. Every message read on the way is taken in: each
    /// update is acknowledged (so the server keeps sending them) and applied to its terminal's screen, and each
    /// workspace view is kept for [`wait_workspace`](Self::wait_workspace).
    pub fn wait(&self, what: &str, pred: impl FnMut(&ServerMsg) -> bool) -> ServerMsg {
        self.wait_or(what, str::to_owned, pred)
    }

    /// [`wait`](Self::wait), naming what did not come as `told` makes it from `what` when the wait gives up.
    fn wait_or(
        &self,
        what: &str,
        told: impl Fn(&str) -> String,
        mut pred: impl FnMut(&ServerMsg) -> bool,
    ) -> ServerMsg {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match self.msgs.recv_deadline(deadline) {
                Ok(m) => {
                    self.take_in(&m);
                    if pred(&m) {
                        return m;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    panic!("no {} within {LIVENESS:?}; {}", told(what), self.log())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!(
                        "the connection closed before {}; {}",
                        told(what),
                        self.log()
                    )
                }
            }
        }
    }

    fn take_in(&self, m: &ServerMsg) {
        if let ServerMsg::Workspace(view) = m {
            *self.shown.borrow_mut() = Some(view.clone());
        }
        if let ServerMsg::TermUpdate(u) = m {
            // A window the server has closed (after `Relaunch`) may still be reading what came before.
            let ack = ClientMsg::FrameDone {
                seq: u.seq,
                draw_ms: 1.0,
            };
            let _ = write_client_msg(&mut &*self.stream, &ack);
            self.screens
                .borrow_mut()
                .entry(u.term)
                .or_default()
                .apply(u);
        }
    }

    /// Every message read for `wait` from now, each taken in as [`wait`](Self::wait) takes it in; fewer if the
    /// connection closes.
    pub fn read_for(&self, wait: Duration) -> Vec<ServerMsg> {
        let deadline = Instant::now() + wait;
        let mut got = Vec::new();
        while let Ok(m) = self.msgs.recv_deadline(deadline) {
            self.take_in(&m);
            got.push(m);
        }
        got
    }

    /// Terminal `term`'s screen as read so far.
    pub fn screen(&self, term: TerminalId) -> Screen {
        self.screens
            .borrow()
            .get(&term)
            .cloned()
            .unwrap_or_default()
    }

    /// Reads until terminal `term`'s screen satisfies `pred` (now, or after an update), and returns it.
    pub fn wait_screen(
        &self,
        term: TerminalId,
        what: &str,
        mut pred: impl FnMut(&Screen) -> bool,
    ) -> Screen {
        if pred(&self.screen(term)) {
            return self.screen(term);
        }
        // The screen as it is when the wait gives up, not as it was when it began.
        let seen = |what: &str| format!("{what}; the screen then:\n{}\n", self.screen(term).text());
        self.wait_or(what, seen, |m| {
            matches!(m, ServerMsg::TermUpdate(u) if u.term == term) && pred(&self.screen(term))
        });
        self.screen(term)
    }

    /// Reads until the workspace view satisfies `pred` (the last one read, or one after it).
    pub fn wait_workspace(&self, what: &str, pred: impl Fn(&WorkspaceView) -> bool) {
        if self.shown.borrow().as_ref().is_some_and(&pred) {
            return;
        }
        let seen = |what: &str| format!("{what}; the view then:\n{:?}\n", self.shown.borrow());
        self.wait_or(
            what,
            seen,
            |m| matches!(m, ServerMsg::Workspace(view) if pred(view)),
        );
    }

    /// Reads until terminal `term`'s next update, and returns it with the screen after it.
    pub fn next_update(&self, term: TerminalId, what: &str) -> (TermUpdate, Screen) {
        match self.wait(
            what,
            |m| matches!(m, ServerMsg::TermUpdate(u) if u.term == term),
        ) {
            ServerMsg::TermUpdate(u) => (u, self.screen(term)),
            _ => unreachable!("the predicate picked an update"),
        }
    }
}

/// Whether `e`, writing to a server, means the server had cut the connection.
fn is_cut(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
    )
}
