//! The non-GUI protocol client: a socket, a reader thread that acknowledges every update at once, and the
//! [`Waiter`] fed by that thread.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use witty_platform::{Stream, connect_at};
use witty_protocol::handshake::{ClientHello, client_handshake};
use witty_protocol::{
    AttachTo, ClientEnv, ClientMsg, FrameReader, LayoutNode, MAX_HANDSHAKE_FRAME, MAX_SERVER_FRAME,
    SUPPORTED_PROTOS, ServerMsg, WorkspaceView, write_client_msg,
};

use crate::waits::{Seen, Waiter};

/// A protocol client that acknowledges every update at once and reports workspace views and screen updates to
/// its [`Waiter`].
pub struct Client {
    stream: Arc<Stream>,
    write_lock: Arc<Mutex<()>>,
    /// What the run waits with.
    pub waits: Waiter,
}

struct SharedStream(Arc<Stream>);

impl io::Read for SharedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

fn send_on(stream: &Stream, lock: &Mutex<()>, msg: &ClientMsg) -> io::Result<()> {
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    write_client_msg(&mut &*stream, msg)
}

impl Client {
    /// Connects to `sock`, attaches as `attach` says (the drained terminal's client the default workspace,
    /// `--preview`'s client an empty window) and sets the refresh rate. Each of the returned client's waits gives
    /// up after `timeout`.
    pub fn connect(
        sock: &Path,
        attach: AttachTo,
        hz: f32,
        timeout: Duration,
    ) -> anyhow::Result<Self> {
        let stream = Arc::new(connect_at(sock)?);
        let write_lock = Arc::new(Mutex::new(()));
        let mut reader =
            FrameReader::with_limit(SharedStream(Arc::clone(&stream)), MAX_HANDSHAKE_FRAME);
        let hello = ClientHello {
            client_version: "drainbench".into(),
            attach,
            launch: None,
            env: ClientEnv::default(),
        };
        client_handshake(
            |m| send_on(&stream, &write_lock, m),
            || reader.read_msg::<ServerMsg>(),
            hello,
            SUPPORTED_PROTOS,
        )?;
        // Welcomed: the answer was read as a handshake frame, the rest under the server's cap.
        reader.set_limit(MAX_SERVER_FRAME);
        send_on(&stream, &write_lock, &ClientMsg::Pace { refresh_hz: hz })?;
        let (tx, seen) = mpsc::channel();
        thread::Builder::new()
            .name("drainbench-client".into())
            .spawn({
                let stream = Arc::clone(&stream);
                let lock = Arc::clone(&write_lock);
                move || read_loop(reader, &stream, &lock, &tx)
            })?;
        Ok(Self {
            stream,
            write_lock,
            waits: Waiter::new(seen, timeout),
        })
    }

    pub fn send(&self, msg: &ClientMsg) -> io::Result<()> {
        send_on(&self.stream, &self.write_lock, msg)
    }

    /// This client once the run waits on it no more: its [`Waiter`], and with it the receiver, is dropped, so the
    /// reader thread discards what it would have reported instead of queueing it for the rest of the run, and
    /// keeps acknowledging every update.
    pub fn into_acker(self) -> Acker {
        Acker {
            _stream: self.stream,
        }
    }
}

/// A connection that only acknowledges updates ([`Client::into_acker`]): `--preview`'s client after its first
/// update.
pub struct Acker {
    _stream: Arc<Stream>,
}

fn active_terms(ws: &WorkspaceView) -> Vec<u64> {
    ws.tabs.get(ws.active_tab as usize).map_or_default(|tab| {
        tab.nodes()
            .iter()
            .filter_map(|n| match n {
                LayoutNode::Leaf(t) => Some(t.0),
                LayoutNode::Split { .. } => None,
            })
            .collect()
    })
}

fn read_loop(
    mut reader: FrameReader<SharedStream>,
    stream: &Stream,
    lock: &Mutex<()>,
    tx: &Sender<Seen>,
) {
    while let Ok(Some(msg)) = reader.read_msg::<ServerMsg>() {
        let seen = match msg {
            ServerMsg::TermUpdate(u) => {
                let done = ClientMsg::FrameDone {
                    seq: u.seq,
                    draw_ms: 1.0,
                };
                if send_on(stream, lock, &done).is_err() {
                    return;
                }
                Seen::Update(Box::new(u))
            }
            ServerMsg::Workspace(w) => Seen::Workspace(active_terms(&w), w.tabs.len()),
            // The bench watches only its screens and its workspace.
            ServerMsg::Welcome { .. }
            | ServerMsg::Incompatible { .. }
            | ServerMsg::SelectedText { .. }
            | ServerMsg::ClosedSessions(_)
            | ServerMsg::ForegroundBusy { .. }
            | ServerMsg::Notice { .. }
            | ServerMsg::WindowClosed
            | ServerMsg::OpenWindow { .. }
            | ServerMsg::TabDropOffered { .. }
            | ServerMsg::Workspaces(_)
            | ServerMsg::RepoOffer { .. }
            | ServerMsg::Activity { .. }
            | ServerMsg::ActivityOutput { .. }
            | ServerMsg::ConsentRequest(_)
            | ServerMsg::ConsentWithdrawn { .. }
            | ServerMsg::TerminalNotification(_)
            | ServerMsg::Overview(_)
            | ServerMsg::Raise { .. }
            | ServerMsg::OpenOverview { .. }
            | ServerMsg::OverviewRequest(_)
            | ServerMsg::Span { .. }
            | ServerMsg::SearchResult { .. }
            | ServerMsg::NeedsYou { .. }
            | ServerMsg::WittyMode { .. }
            | ServerMsg::SearchMatches { .. }
            | ServerMsg::QuickMatches { .. }
            | ServerMsg::AgentMessages { .. }
            | ServerMsg::HandedOff
            | ServerMsg::Link { .. }
            | ServerMsg::Upgrading
            | ServerMsg::Relaunch { .. }
            | ServerMsg::UpgradeAborted { .. }
            | ServerMsg::Exiting
            | ServerMsg::CloseAsks { .. }
            | ServerMsg::GitResult { .. }
            | ServerMsg::GitChanged { .. }
            | ServerMsg::Installed { .. }
            | ServerMsg::GitExpired { .. }
            | ServerMsg::GitEvent { .. }
            | ServerMsg::LayoutPanels { .. }
            | ServerMsg::HostingResult { .. }
        | ServerMsg::ClipboardQuestion { .. }
        | ServerMsg::ClipboardWrite { .. }
            | ServerMsg::Placed { .. }
            // Nothing in the bench sends `Sync`.
            | ServerMsg::Synced { .. } => continue,
        };
        // The run may have finished and stopped listening; keep acking anyway.
        let _ = tx.send(seen);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use witty_platform::{accept, listen_at, set_read_timeout};
    use witty_protocol::{TermUpdate, write_msg};

    use super::*;

    /// `--preview`'s client drops its receiver once the preview has streamed (`Client::into_acker`), so its updates
    /// are not queued for the rest of the run; its reader must keep acknowledging every update, or the server's
    /// pacer would stop pushing to it.
    #[test]
    fn the_reader_keeps_acking_after_its_receiver_is_dropped() {
        let dir = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .unwrap();
        let sock = dir.path().join("s");
        let listener = listen_at(&sock).unwrap();
        let stream = Arc::new(connect_at(&sock).unwrap());
        let server = accept(&listener).unwrap();
        set_read_timeout(&server, Some(Duration::from_secs(5))).unwrap();
        let lock = Arc::new(Mutex::new(()));
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let reader = FrameReader::new(SharedStream(Arc::clone(&stream)));
        let thread = thread::spawn({
            let stream = Arc::clone(&stream);
            move || read_loop(reader, &stream, &lock, &tx)
        });
        let mut acks = FrameReader::new(&server);
        for seq in 1..=3 {
            let mut u = TermUpdate::default();
            u.seq = seq;
            write_msg(&mut &server, &ServerMsg::TermUpdate(u)).unwrap();
            let Some(ClientMsg::FrameDone { seq: acked, .. }) = acks.read_msg().unwrap() else {
                panic!("update {seq} was not acknowledged");
            };
            assert_eq!(acked, seq);
        }
        drop(acks);
        drop(server);
        thread.join().unwrap();
    }
}
