//! A Witty that the tests of the MCP server and the waiting hook play: a real control socket whose calls the test
//! answers.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use witty_agents::{Caller, ConnectionId, ControlCall, ControlListener, ControlReply, ControlSink};

/// How long a test waits for what must happen before failing.
pub(crate) const WAIT: Duration = Duration::from_secs(60);

pub(crate) struct Witty {
    dir: tempfile::TempDir,
    sink: Arc<Calls>,
    pub(crate) calls: Receiver<ControlCall>,
    listener: Option<ControlListener>,
}

struct Calls(Sender<ControlCall>);

impl ControlSink for Calls {
    fn call(&self, c: ControlCall) {
        let _ = self.0.send(c);
    }
    fn undelivered(&self, _: ConnectionId) {}
}

impl Witty {
    pub(crate) fn start() -> Self {
        let mut witty = Self::stopped();
        witty.serve();
        witty
    }

    /// One that does not run yet.
    pub(crate) fn stopped() -> Self {
        let (tx, calls) = unbounded();
        Self {
            dir: tempfile::tempdir().unwrap(),
            sink: Arc::new(Calls(tx)),
            calls,
            listener: None,
        }
    }

    pub(crate) fn serve(&mut self) {
        let ancestors = Arc::new(|_| Vec::new());
        let listener = ControlListener::start(&self.socket(), ancestors, self.sink.clone());
        self.listener = Some(listener.unwrap());
    }

    /// Goes away as for an upgrade, which ends every connection.
    pub(crate) fn stop(&mut self) {
        self.listener = None;
    }

    pub(crate) fn socket(&self) -> PathBuf {
        self.dir.path().join("control.sock")
    }

    /// The environment of an agent in terminal 7.
    pub(crate) fn var(&self, name: &str) -> Option<OsString> {
        match name {
            "WITTY_TERMINAL_ID" => Some("7".into()),
            "WITTY_HOOK_SOCKET" => Some(self.dir.path().join("hooks.sock").into()),
            _ => None,
        }
    }

    pub(crate) fn next(&self) -> ControlCall {
        self.calls.recv_timeout(WAIT).expect("a call to Witty")
    }

    /// Asserts that no call has come that the test has not taken.
    pub(crate) fn not_called(&self) {
        assert!(self.calls.is_empty(), "Witty was called");
    }
}

/// The Claude Code in terminal 7.
pub(crate) fn claude_caller() -> Caller {
    Caller {
        adapter: "claude-code".to_owned(),
        terminal: Some(7),
        thread: None,
    }
}

pub(crate) fn refuse(call: &ControlCall, code: &str, text: &str) {
    let (code, text) = (code.to_owned(), text.to_owned());
    call.reply.send(ControlReply::Error { code, text }).unwrap();
}

/// Whether the connection of `c` ends.
pub(crate) fn ends(c: &ControlCall) -> bool {
    c.gone.recv_timeout(WAIT) == Err(RecvTimeoutError::Disconnected)
}
