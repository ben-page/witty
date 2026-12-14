//! The hook socket: `jetty-server hook <adapter-id>` sends one line per hook event (ADR-0019).
//!
//! One accept thread; each connection gets a short thread of its own that checks the peer's user
//! and reads one line of at most [`HOOK_LINE_MAX`] bytes within the configured line timeout (standards §1.5), so a
//! silent or slow peer never delays another.

use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use jetty_core::AdapterId;
use jetty_core::TerminalId;
use jetty_platform::{
    Listener, Stream, accept, listen_at, listener_fd, listener_into_fd, peer_is_us,
    set_read_timeout, shutdown_listener, wake_accept,
};
use serde_json::Value;

use crate::host::{AgentHostError, HostMsg};

/// Longest hook line, newline excluded: the listener accepts no more and [`hook_line`] writes no more.
pub const HOOK_LINE_MAX: usize = 64 * 1024;
/// The default time a peer has to send its whole line.
pub(crate) const HOOK_LINE_TIMEOUT: Duration = Duration::from_secs(2);
/// Most connections read at once; more are closed at once.
const MAX_CONNECTIONS: usize = 64;
/// Pause after a failed `accept` (e.g. out of file descriptors).
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);
/// The longest [`HookListener::release`] waits for its accept thread to end once woken.
const HOOK_STOP_WAIT: Duration = Duration::from_secs(1);
/// The accept thread's name.
const THREAD_NAME: &str = "jetty-agents-hooks";

/// The listening hook socket. Dropping it stops the accept thread and removes the socket file;
/// [`release`](Self::release) stops the thread and keeps the file.
pub(crate) struct HookListener {
    /// `None` once released.
    listener: Option<Arc<Listener>>,
    stop: Arc<AtomicBool>,
    accept: Option<thread::JoinHandle<()>>,
    /// Disconnects when the accept thread ends, however it ends.
    ended: Receiver<()>,
}

impl HookListener {
    /// Binds `path` and starts the accept thread; each valid line reaches `host`.
    pub(crate) fn start(
        path: &Path,
        host: Sender<HostMsg>,
        line_timeout: Duration,
    ) -> Result<Self, AgentHostError> {
        let listener = listen_at(path).map_err(|source| AgentHostError::Listen {
            path: path.to_path_buf(),
            source,
        })?;
        Self::on(listener, host, line_timeout)
    }

    /// Starts the accept thread on `listener`, a hook socket already listening (one an upgrade's old server handed
    /// over, or one bound after it let go of its own); each valid line reaches `host`.
    pub(crate) fn on(
        listener: Listener,
        host: Sender<HostMsg>,
        line_timeout: Duration,
    ) -> Result<Self, AgentHostError> {
        Self::on_with(listener, host, line_timeout, Box::new(|| {}))
    }

    /// [`on`](Self::on), running `after_accept` in the accept thread after each `accept` returns (a test holds the
    /// thread there).
    fn on_with(
        listener: Listener,
        host: Sender<HostMsg>,
        line_timeout: Duration,
        after_accept: Box<dyn Fn() + Send>,
    ) -> Result<Self, AgentHostError> {
        let listener = Arc::new(listener);
        let (ended_tx, ended) = crossbeam_channel::bounded::<()>(0);
        let stop = Arc::new(AtomicBool::new(false));
        let (l, s) = (Arc::clone(&listener), Arc::clone(&stop));
        let accept = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let _ended = ended_tx;
                accept_loop(&l, &host, &s, line_timeout, &*after_accept);
            })
            .map_err(|source| AgentHostError::Thread {
                name: THREAD_NAME.to_owned(),
                source,
            })?;
        Ok(Self {
            listener: Some(listener),
            stop,
            accept: Some(accept),
            ended,
        })
    }

    /// A copy of the listening socket's descriptor, for an upgrade to hand to the new server (ADR-0037).
    ///
    /// # Errors
    /// The copy failed (no descriptors left), or the listener was released.
    pub(crate) fn copy_fd(&self) -> io::Result<OwnedFd> {
        let listener = self
            .listener
            .as_deref()
            .ok_or(io::ErrorKind::NotConnected)?;
        listener_fd(listener).try_clone_to_owned()
    }

    /// Stops taking connections while the socket goes on listening for whoever else holds it (an upgrade's new
    /// server): the accept thread is woken without shutting the socket down and joined, and the socket's descriptor
    /// is returned with its file left at its path. `None` when the thread could not be woken, or did not end within
    /// [`HOOK_STOP_WAIT`] once woken: it is left running, and the listener kept open until the process exits, so no
    /// later drop removes the file.
    pub(crate) fn release(mut self) -> Option<OwnedFd> {
        let listener = self.listener.take()?;
        self.stop.store(true, Ordering::Release);
        if let Err(e) = wake_accept(&listener) {
            tracing::warn!(error = %e, "could not wake the hook accept thread; leaving it");
            // The thread holds a handle too: leaking this one means the last is never dropped.
            std::mem::forget(listener);
            drop(self.accept.take());
            return None;
        }
        // Woken, the thread drops its handle once it has seen `stop`; a bound on that, never an unbounded join.
        match self.ended.recv_timeout(HOOK_STOP_WAIT) {
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!("the hook accept thread did not end in time; leaving it");
                std::mem::forget(listener);
                drop(self.accept.take());
                return None;
            }
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {}
        }
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
        match Arc::try_unwrap(listener) {
            Ok(l) => Some(listener_into_fd(l)),
            Err(shared) => {
                std::mem::forget(shared);
                None
            }
        }
    }
}

impl Drop for HookListener {
    fn drop(&mut self) {
        // Released: nothing is left to stop.
        let Some(listener) = self.listener.take() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        if let Err(e) = shutdown_listener(&listener) {
            tracing::debug!(error = %e, "hook listener shutdown");
        }
        // The accept thread wakes at once and drops its handle, so the socket file is gone when
        // this returns.
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

/// Decrements the live-connection count when a connection thread ends, however it ends.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn accept_loop(
    listener: &Listener,
    host: &Sender<HostMsg>,
    stop: &AtomicBool,
    line_timeout: Duration,
    after_accept: &dyn Fn(),
) {
    let live = Arc::new(AtomicUsize::new(0));
    loop {
        let conn = accept(listener);
        after_accept();
        if stop.load(Ordering::Acquire) {
            break;
        }
        match conn {
            Ok(stream) => {
                if live.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                    live.fetch_sub(1, Ordering::AcqRel);
                    tracing::debug!("too many hook connections; one closed");
                    continue;
                }
                let slot = Slot(Arc::clone(&live));
                let host = host.clone();
                let spawned = thread::Builder::new()
                    .name("jetty-agents-hook".to_owned())
                    .spawn(move || {
                        let _slot = slot;
                        serve(&stream, &host, line_timeout);
                    });
                if let Err(e) = spawned {
                    tracing::warn!(error = %e, "no thread for a hook connection; dropped");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "hook accept failed");
                thread::sleep(ACCEPT_BACKOFF);
            }
        }
    }
}

/// Reads one hook line from `stream` and hands it to the host.
fn serve(stream: &Stream, host: &Sender<HostMsg>, line_timeout: Duration) {
    if !peer_is_us(stream) {
        tracing::warn!("refused a hook connection from another user");
        return;
    }
    let Some(line) = read_line(stream, line_timeout) else {
        tracing::debug!("hook connection dropped: no line within the limits");
        return;
    };
    if let Some((terminal, adapter, json)) = parse_line(&line) {
        let _ = host.send(HostMsg::Hook {
            terminal,
            adapter,
            json,
        });
    } else {
        tracing::debug!("malformed hook line ignored");
    }
}

/// One line (without its newline; end of stream also ends it) of at most [`HOOK_LINE_MAX`] bytes,
/// read within `timeout` in total; `None` if it is longer, slower, or the read fails.
fn read_line(stream: &Stream, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut line = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        set_read_timeout(stream, Some(left)).ok()?;
        let mut reader = stream;
        let n = match reader.read(&mut chunk) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if n == 0 {
            return (!line.is_empty()).then_some(line);
        }
        let got = &chunk[..n];
        if let Some(nl) = got.iter().position(|&b| b == b'\n') {
            line.extend_from_slice(&got[..nl]);
            return (line.len() <= HOOK_LINE_MAX).then_some(line);
        }
        line.extend_from_slice(got);
        if line.len() > HOOK_LINE_MAX {
            return None;
        }
    }
}

/// The line a hook client sends: `{"terminal":<terminal>,"adapter":"<adapter>","event":<event>}`
/// and a newline, where `event` is a JSON object. `None` if `event` holds a newline or the line,
/// newline excluded, is longer than [`HOOK_LINE_MAX`]: an event is dropped whole, never cut.
#[must_use]
pub fn hook_line(terminal: u64, adapter: &AdapterId, event: &[u8]) -> Option<Vec<u8>> {
    if event.contains(&b'\n') {
        return None;
    }
    // An adapter id is `[a-z0-9_-]`: nothing in it needs escaping in JSON.
    let mut line =
        format!("{{\"terminal\":{terminal},\"adapter\":\"{adapter}\",\"event\":").into_bytes();
    line.extend_from_slice(event);
    line.extend_from_slice(b"}\n");
    (line.len() <= HOOK_LINE_MAX + 1).then_some(line)
}

/// `{"terminal":<u64>,"adapter":"<id>","event":{…}}` as the terminal, the adapter and the
/// event's JSON. A line with no `adapter` names none (a hook client from a build before lines
/// named their adapter); one whose `adapter` is not a valid id is refused.
fn parse_line(line: &[u8]) -> Option<(TerminalId, Option<AdapterId>, Vec<u8>)> {
    let v: Value = serde_json::from_slice(line).ok()?;
    let terminal = v.get("terminal")?.as_u64()?;
    let adapter = match v.get("adapter") {
        None => None,
        Some(a) => Some(AdapterId::new(a.as_str()?).ok()?),
    };
    let event = v.get("event").filter(|e| e.is_object())?;
    Some((
        TerminalId::from(terminal),
        adapter,
        serde_json::to_vec(event).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn parse_line_takes_terminal_and_event_object() {
        let (t, adapter, json) =
            parse_line(br#"{"terminal":7,"event":{"hook_event_name":"Stop"}}"#).unwrap();
        assert_eq!(t, TerminalId::from(7));
        assert_eq!(adapter, None, "a line without an id names no adapter");
        assert_eq!(json, br#"{"hook_event_name":"Stop"}"#);
        for bad in [
            &br#"{"terminal":"7","event":{}}"#[..],
            br#"{"terminal":-1,"event":{}}"#,
            br#"{"terminal":7,"event":"x"}"#,
            br#"{"terminal":7}"#,
            b"[]",
            b"not json",
        ] {
            assert_eq!(parse_line(bad), None, "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn parse_line_takes_the_adapter_id_and_drops_a_bad_one() {
        let (t, adapter, json) =
            parse_line(br#"{"terminal":7,"adapter":"claude-code","event":{"a":1}}"#).unwrap();
        assert_eq!(t, TerminalId::from(7));
        assert_eq!(adapter, Some(AdapterId::new("claude-code").unwrap()));
        assert_eq!(json, br#"{"a":1}"#);
        let long = format!(
            r#"{{"terminal":7,"adapter":"{}","event":{{}}}}"#,
            "a".repeat(65)
        );
        for bad in [
            &br#"{"terminal":7,"adapter":7,"event":{}}"#[..],
            br#"{"terminal":7,"adapter":null,"event":{}}"#,
            br#"{"terminal":7,"adapter":["claude-code"],"event":{}}"#,
            br#"{"terminal":7,"adapter":"","event":{}}"#,
            br#"{"terminal":7,"adapter":"Claude","event":{}}"#,
            br#"{"terminal":7,"adapter":"a b","event":{}}"#,
            long.as_bytes(),
        ] {
            assert_eq!(parse_line(bad), None, "{}", String::from_utf8_lossy(bad));
        }
    }

    /// Released, the hook socket stops being served here (its accept thread is joined) but keeps listening, its
    /// file kept: the descriptor returned takes the next connection.
    #[test]
    fn a_released_listener_keeps_its_file_and_hands_its_socket_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.sock");
        let (tx, _rx) = crossbeam_channel::unbounded();
        let hooks = HookListener::start(&path, tx, HOOK_LINE_TIMEOUT).unwrap();
        let fd = hooks.release().expect("released");
        assert!(path.exists(), "the socket file was removed");
        let _client = jetty_platform::connect_at(&path).unwrap();
        let listener = std::os::unix::net::UnixListener::from(fd);
        listener.set_nonblocking(true).unwrap();
        assert!(
            listener.accept().is_ok(),
            "the released socket does not take the connection"
        );
    }

    /// An accept thread that does not end once woken must not hold `release` past its bound; the listener stays open
    /// and its file stays.
    #[test]
    fn a_release_whose_accept_thread_does_not_end_returns_within_its_bound() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.sock");
        let (tx, _rx) = crossbeam_channel::unbounded();
        let (hold_tx, hold_rx) = crossbeam_channel::bounded::<()>(0);
        let listener = listen_at(&path).unwrap();
        let hooks = HookListener::on_with(
            listener,
            tx,
            HOOK_LINE_TIMEOUT,
            Box::new(move || {
                let _ = hold_rx.recv();
            }),
        )
        .unwrap();
        let started = Instant::now();
        assert!(hooks.release().is_none());
        assert!(
            started.elapsed() < HOOK_STOP_WAIT + Duration::from_millis(500),
            "{:?}",
            started.elapsed()
        );
        assert!(path.exists(), "the socket file was removed");
        drop(hold_tx);
    }

    /// Sends `bytes` to a fresh listener and returns what `read_line` made of them.
    fn read_back(bytes: Vec<u8>) -> Option<Vec<u8>> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.sock");
        let listener = listen_at(&path).unwrap();
        let writer = std::thread::spawn({
            let path = path.clone();
            move || {
                let stream = jetty_platform::connect_at(&path).unwrap();
                let _ = (&stream).write_all(&bytes);
            }
        });
        let stream = accept(&listener).unwrap();
        let got = read_line(&stream, HOOK_LINE_TIMEOUT);
        writer.join().unwrap();
        got
    }

    #[test]
    fn the_hook_clients_line_is_what_the_listener_reads() {
        let event = br#"{"hook_event_name":"Stop"}"#;
        let claude = AdapterId::new("claude-code").unwrap();
        let line = crate::hook_line(7, &claude, event).unwrap();
        let got = read_back(line.clone()).unwrap();
        assert_eq!(
            parse_line(&got),
            Some((TerminalId::from(7), Some(claude.clone()), event.to_vec()))
        );
        // A line of exactly the limit is written and read.
        let fixed = line.len() - event.len();
        let pad = "x".repeat(HOOK_LINE_MAX + 1 - fixed - 8);
        let big = format!("{{\"k\":\"{pad}\"}}");
        let at = crate::hook_line(7, &claude, big.as_bytes()).unwrap();
        assert_eq!(at.len(), HOOK_LINE_MAX + 1);
        assert_eq!(read_back(at).unwrap().len(), HOOK_LINE_MAX);
        // One byte more is refused by the writer, and by the reader.
        let over = format!("{{\"k\":\"{pad}x\"}}");
        assert_eq!(crate::hook_line(7, &claude, over.as_bytes()), None);
        let mut raw = format!("{{\"terminal\":7,\"adapter\":\"claude-code\",\"event\":{over}}}\n")
            .into_bytes();
        assert_eq!(raw.len(), HOOK_LINE_MAX + 2);
        assert_eq!(read_back(raw.clone()), None);
        raw.pop();
        assert_eq!(read_back(raw), None);
    }
}
