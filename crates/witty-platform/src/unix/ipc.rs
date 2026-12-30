//! The per-user server socket and peer checks.

use crate::PlatformError;
use interprocess::local_socket::{GenericFilePath, ListenerOptions, ToFsName, prelude::*};
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use std::io;
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

/// The server's listening socket and a connected byte stream. Re-exported so
/// other crates need no direct dependency on the transport crate; `&Stream`
/// implements `Read` and `Write`.
pub use interprocess::local_socket::{Listener, Stream};

/// Binds the server socket at the default path.
///
/// # Errors
/// See [`socket_path`](crate::socket_path) and [`listen_at`].
pub fn listen() -> Result<Listener, PlatformError> {
    listen_at(&crate::socket_path()?)
}

/// Connects to the server socket at the default path.
///
/// # Errors
/// See [`socket_path`](crate::socket_path) and [`connect_at`].
pub fn connect() -> Result<Stream, PlatformError> {
    connect_at(&crate::socket_path()?)
}

fn bind(path: &Path) -> io::Result<Listener> {
    let name = path.to_fs_name::<GenericFilePath>()?;
    // Dropping the listener removes the file (clean exit). After a crash the
    // file stays behind; `listen_at` removes it only once a connect fails.
    ListenerOptions::new().name(name).create_sync()
}

/// Binds a listener at `path`.
///
/// Callers that may race with another server start-up must hold a
/// [`crate::ServerLock`] first (`bind` and `listen` are separate steps, so without
/// the lock a half-started server could be mistaken for a stale one).
///
/// If the path is already bound, a connect is tried: success means a server is
/// running ([`PlatformError::AlreadyRunning`]); `ConnectionRefused` or
/// `NotFound` means the file is stale, so it is removed and the bind is
/// retried once. Any other connect error is returned unchanged.
///
/// # Errors
/// [`PlatformError::AlreadyRunning`] or an I/O error.
pub fn listen_at(path: &Path) -> Result<Listener, PlatformError> {
    super::listen::bind_or_replace_stale(path, bind, raw_connect)
}

/// Connects to the server socket at `path`.
///
/// # Errors
/// An I/O error with the path as context.
pub fn connect_at(path: &Path) -> Result<Stream, PlatformError> {
    raw_connect(path).map_err(|e| PlatformError::io("connect", path, e))
}

/// Why [`connect_trusted_at`] gave no stream.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Nothing could be connected to (no server, or the connect failed).
    #[error(transparent)]
    Unreachable(PlatformError),
    /// Something answered, but its process runs as another user.
    #[error("the server socket belongs to another user")]
    UntrustedPeer,
}

/// Connects to the server socket at `path` and checks that the server runs
/// as our user ([`peer_is_us`]). Every client path that talks to a server
/// uses this, so none can connect without the check.
///
/// # Errors
/// [`ConnectError::Unreachable`] when the connect fails;
/// [`ConnectError::UntrustedPeer`] when another user's process answered.
pub fn connect_trusted_at(path: &Path) -> Result<Stream, ConnectError> {
    let stream = connect_at(path).map_err(ConnectError::Unreachable)?;
    if peer_is_us(&stream) {
        Ok(stream)
    } else {
        Err(ConnectError::UntrustedPeer)
    }
}

fn raw_connect(path: &Path) -> io::Result<Stream> {
    Stream::connect(path.to_fs_name::<GenericFilePath>()?)
}

/// Waits for the next connection on `listener`.
///
/// # Errors
/// Any `accept` failure, including the `InvalidInput` that follows
/// [`shutdown_listener`].
pub fn accept(listener: &Listener) -> io::Result<Stream> {
    listener.accept()
}

/// Wakes every thread blocked in [`accept`] on `listener` (it then fails) and
/// makes later accepts fail too. Used to stop an accept loop; the socket file
/// is still removed when the listener is dropped.
///
/// # Errors
/// The `shutdown` call failed.
pub fn shutdown_listener(listener: &Listener) -> io::Result<()> {
    let Listener::UdSocket(l) = listener;
    rustix::net::shutdown(l.as_fd(), rustix::net::Shutdown::Both).map_err(io::Error::from)
}

/// `listener`'s listening socket, to copy for another process (an upgrade's new server, ADR-0037).
#[must_use]
pub fn listener_fd(listener: &Listener) -> BorrowedFd<'_> {
    let Listener::UdSocket(l) = listener;
    l.as_fd()
}

/// `listener`'s socket as a plain descriptor, its socket file kept: closing it closes this process's copy only, and
/// the file stays at its path for whoever else holds the socket. Dropping the [`Listener`] itself removes the file.
#[must_use]
pub fn listener_into_fd(listener: Listener) -> OwnedFd {
    let Listener::UdSocket(l) = listener;
    l.into()
}

/// The listening socket `fd` another process handed over (an upgrade's old server, ADR-0037) as a [`Listener`]. Its
/// socket file is not this process's: dropping the listener closes this copy and leaves the file.
///
/// # Errors
/// `InvalidInput` when `fd` is not a listening socket; the check failed.
#[cfg(target_os = "linux")]
pub fn listener_from_fd(fd: OwnedFd) -> io::Result<Listener> {
    if !rustix::net::sockopt::socket_acceptconn(&fd)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a listening socket",
        ));
    }
    let l = interprocess::os::unix::uds_local_socket::Listener::from(fd);
    Ok(Listener::UdSocket(l))
}

/// Makes this process the one a connection to `listener` sees as its peer (`SO_PEERCRED`, [`peer_pid`]): a
/// listening socket's credentials are those of the process that last called `listen` on it, and a socket another
/// process handed over (an upgrade's old server, ADR-0037) still names that process, so a client would pin a server
/// that has exited. Calling `listen` again, as this does, takes them over; the queue of connections is kept.
///
/// # Errors
/// The `listen` call failed.
pub fn claim_listener(listener: &Listener) -> io::Result<()> {
    let Listener::UdSocket(l) = listener;
    // The standard library's and `interprocess`'s backlog: the system's most.
    rustix::net::listen(l.as_fd(), -1).map_err(io::Error::from)
}

/// Wakes a thread blocked in [`accept`] on `listener` while the socket goes on listening (unlike
/// [`shutdown_listener`], after which no process can accept on it): connects to the listener's own address and hangs
/// up at once. The woken thread accepts that connection, or one queued before it; a connection still queued goes to
/// whoever accepts on the socket next.
///
/// # Errors
/// The listener's address cannot be read, or the connect failed.
pub fn wake_accept(listener: &Listener) -> io::Result<()> {
    let Listener::UdSocket(l) = listener;
    let addr = l.inner().local_addr()?;
    std::os::unix::net::UnixStream::connect_addr(&addr).map(drop)
}

/// Sets the receive timeout (`SO_RCVTIMEO`) of `stream`; `None` clears it, so
/// reads block again. A read that times out fails with `WouldBlock`.
///
/// # Errors
/// `InvalidInput` for `Some(Duration::ZERO)` (the OS would read it as "no
/// timeout"), or the `setsockopt` failure.
pub fn set_read_timeout(stream: &Stream, timeout: Option<Duration>) -> io::Result<()> {
    if timeout == Some(Duration::ZERO) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a zero read timeout is not allowed",
        ));
    }
    let Stream::UdSocket(s) = stream;
    set_socket_timeout(s.as_fd(), Timeout::Recv, timeout).map_err(io::Error::from)
}

/// Sets the send timeout (`SO_SNDTIMEO`) of `stream`; `None` clears it, so writes block again. A write
/// that can send nothing for that long fails with `WouldBlock`; one that sent a part returns its length.
///
/// # Errors
/// As [`set_read_timeout`].
pub fn set_write_timeout(stream: &Stream, timeout: Option<Duration>) -> io::Result<()> {
    if timeout == Some(Duration::ZERO) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a zero write timeout is not allowed",
        ));
    }
    let Stream::UdSocket(s) = stream;
    set_socket_timeout(s.as_fd(), Timeout::Send, timeout).map_err(io::Error::from)
}

/// Shuts down both directions of `stream`: reads blocked on other threads
/// return end-of-file and the peer sees the connection close, even while
/// other handles to the stream are still open.
///
/// # Errors
/// The `shutdown` call failed (for example, the peer is already gone).
pub fn shutdown_stream(stream: &Stream) -> io::Result<()> {
    let Stream::UdSocket(s) = stream;
    s.inner().shutdown(Shutdown::Both)
}

/// Shuts down the reading half of `stream`: what the peer already sent can still be read, then end-of-file comes, also
/// for a read blocked on another thread. The peer can send no more, and still reads what this side writes.
///
/// # Errors
/// The `shutdown` call failed (for example, the peer is already gone).
pub fn shutdown_stream_read(stream: &Stream) -> io::Result<()> {
    let Stream::UdSocket(s) = stream;
    s.inner().shutdown(Shutdown::Read)
}

/// Shuts down the writing half of `stream`: the peer reads what was already
/// written, then end-of-file, while this side can still read what the peer
/// sends.
///
/// # Errors
/// The `shutdown` call failed (for example, the peer is already gone).
pub fn shutdown_stream_write(stream: &Stream) -> io::Result<()> {
    let Stream::UdSocket(s) = stream;
    s.inner().shutdown(Shutdown::Write)
}

/// This process's effective user id.
#[must_use]
pub fn own_euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Whether the peer of `s` runs as our effective user. `false` on any error.
#[must_use]
pub fn peer_is_us(s: &Stream) -> bool {
    s.peer_creds()
        .ok()
        .and_then(|c| c.euid())
        .is_some_and(|uid| uid == own_euid())
}

/// The process id of the peer of `s` (`SO_PEERCRED`): for a connected
/// client, the process that created the listening socket. The kernel
/// records it at `connect`/`listen`, so the process may have exited and the
/// pid may name another process by now: open a [`ProcessHandle`](crate::ProcessHandle) on
/// it right away and check its name before acting on it. `None` on any
/// error.
#[must_use]
pub fn peer_pid(s: &Stream) -> Option<u32> {
    s.peer_creds()
        .ok()
        .and_then(|c| c.pid())
        .and_then(|pid| u32::try_from(pid).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// How long a test waits for a thread it started before failing.
    const WAIT: Duration = Duration::from_secs(10);

    /// The calling thread's kernel thread id.
    #[cfg(target_os = "linux")]
    fn own_tid() -> String {
        let link = std::fs::read_link("/proc/thread-self").unwrap();
        link.file_name().unwrap().to_string_lossy().into_owned()
    }

    /// Waits until thread `tid` of this process sleeps (state `S`), which is
    /// where a thread blocked in `read` or `accept` sits; fails after `WAIT`.
    #[cfg(target_os = "linux")]
    fn wait_until_blocked(tid: &str) {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).unwrap();
            // "pid (comm) S ...": the comm may hold spaces and parentheses.
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.trim_start().chars().next());
            if state == Some('S') {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "thread {tid} never blocked: {stat}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A woken accept returns (with the waking connection) while the socket still listens: once the listener is
    /// a plain descriptor, its file stays, and a copy of the socket takes the next connection.
    #[test]
    fn a_woken_accept_leaves_the_socket_listening_and_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = std::sync::Arc::new(listen_at(&path).unwrap());
        let copy = listener_fd(&listener).try_clone_to_owned().unwrap();
        let accepting = std::sync::Arc::clone(&listener);
        let (tid_tx, tid) = std::sync::mpsc::channel();
        let woken = std::thread::spawn(move || {
            tid_tx.send(own_tid()).unwrap();
            accept(&accepting).map(drop)
        });
        wait_until_blocked(&tid.recv_timeout(WAIT).unwrap());
        wake_accept(&listener).unwrap();
        assert!(
            woken.join().unwrap().is_ok(),
            "the waking connection is accepted"
        );
        let listener = std::sync::Arc::into_inner(listener).unwrap();
        drop(listener_into_fd(listener));
        assert!(path.exists(), "the socket file was removed");
        let _client = connect_at(&path).unwrap();
        let copy = std::os::unix::net::UnixListener::from(copy);
        copy.set_nonblocking(true).unwrap();
        assert!(copy.accept().is_ok(), "the socket stopped listening");
    }

    /// A listening socket handed over as a descriptor accepts in the process that takes it, and dropping it leaves
    /// the socket file; anything else is refused.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_handed_over_listener_accepts_and_leaves_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let original = listen_at(&path).unwrap();
        let taken = listener_from_fd(listener_fd(&original).try_clone_to_owned().unwrap()).unwrap();
        drop(listener_into_fd(original));
        let _client = connect_at(&path).unwrap();
        assert!(accept(&taken).is_ok());
        drop(taken);
        assert!(path.exists(), "the socket file was removed");
        let file: OwnedFd = std::fs::File::open(dir.path()).unwrap().into();
        assert!(listener_from_fd(file).is_err(), "a folder is no listener");
        let (stream, _other) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(
            listener_from_fd(stream.into()).err().map(|e| e.kind()),
            Some(io::ErrorKind::InvalidInput),
            "a connected socket is no listener"
        );
    }

    /// A claimed listener keeps listening, and a connection queued before the claim is still accepted.
    #[test]
    fn a_claimed_listener_keeps_its_queue_and_listens_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let _queued = connect_at(&path).unwrap();
        claim_listener(&listener).unwrap();
        let _later = connect_at(&path).unwrap();
        assert!(accept(&listener).is_ok());
        assert!(accept(&listener).is_ok());
    }

    #[test]
    fn listen_connect_roundtrip_and_peer_is_us() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let server = std::thread::spawn(move || {
            let mut s = listener.accept().unwrap();
            assert!(peer_is_us(&s));
            let mut buf = [0u8; 4];
            s.read_exact(&mut buf).unwrap();
            s.write_all(&buf).unwrap();
        });
        let mut c = connect_at(&path).unwrap();
        assert!(peer_is_us(&c));
        c.write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        c.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        server.join().unwrap();
    }

    #[test]
    fn a_trusted_connect_reaches_our_own_listener() {
        // A peer of another user cannot be built in a test, so the
        // `UntrustedPeer` arm is NOT MEASURED; it is one `match` on `peer_is_us`.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let c = connect_trusted_at(&path).unwrap();
        let s = accept(&listener).unwrap();
        assert!(peer_is_us(&s));
        drop(c);
    }

    #[test]
    fn no_listener_is_unreachable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("none.sock");
        assert!(matches!(
            connect_trusted_at(&path),
            Err(ConnectError::Unreachable(_))
        ));
    }

    #[test]
    fn peer_pid_names_the_listening_process() {
        // Listener and client live in this one test process, so each side's
        // peer is this process.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let c = connect_at(&path).unwrap();
        let s = accept(&listener).unwrap();
        assert_eq!(peer_pid(&c), Some(std::process::id()));
        assert_eq!(peer_pid(&s), Some(std::process::id()));
    }

    #[test]
    fn live_server_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let _first = listen_at(&path).unwrap();
        assert!(matches!(
            listen_at(&path),
            Err(PlatformError::AlreadyRunning { .. })
        ));
    }

    #[test]
    fn read_timeout_expires_and_can_be_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let mut c = connect_at(&path).unwrap();
        let s = accept(&listener).unwrap();
        set_read_timeout(&s, Some(std::time::Duration::from_millis(50))).unwrap();
        let mut buf = [0u8; 1];
        let err = (&s).read(&mut buf).unwrap_err();
        assert!(matches!(
            err.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ));
        set_read_timeout(&s, None).unwrap();
        c.write_all(b"x").unwrap();
        (&s).read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"x");
        assert_eq!(
            set_read_timeout(&s, Some(std::time::Duration::ZERO))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn a_write_to_a_peer_that_does_not_read_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let _silent = connect_at(&path).unwrap();
        let s = accept(&listener).unwrap();
        set_write_timeout(&s, Some(Duration::from_millis(50))).unwrap();
        let (done, result) = std::sync::mpsc::channel();
        // Far more than a socket buffers.
        std::thread::spawn(move || done.send((&s).write_all(&vec![0; 16 << 20])));
        let err = result
            .recv_timeout(WAIT)
            .expect("the write blocks")
            .unwrap_err();
        assert!(matches!(
            err.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ));
        let s = connect_at(&path).unwrap();
        assert_eq!(
            set_write_timeout(&s, Some(Duration::ZERO))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn shutdown_stream_ends_a_blocked_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let _c = connect_at(&path).unwrap();
        let s = std::sync::Arc::new(accept(&listener).unwrap());
        let (started, running) = std::sync::mpsc::channel();
        let reader = std::thread::spawn({
            let s = std::sync::Arc::clone(&s);
            move || {
                let mut buf = [0u8; 1];
                started.send(own_tid()).unwrap();
                (&*s).read(&mut buf)
            }
        });
        wait_until_blocked(&running.recv_timeout(WAIT).unwrap());
        shutdown_stream(&s).unwrap();
        assert_eq!(reader.join().unwrap().unwrap(), 0);
    }

    #[test]
    fn shutdown_stream_write_ends_only_the_writing_half() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let c = connect_at(&path).unwrap();
        let s = accept(&listener).unwrap();
        (&s).write_all(b"x").unwrap();
        shutdown_stream_write(&s).unwrap();
        // The peer reads what was written, then the end.
        let mut got = Vec::new();
        (&c).read_to_end(&mut got).unwrap();
        assert_eq!(got, b"x");
        // The peer can still write, and this side still reads it.
        (&c).write_all(b"y").unwrap();
        let mut buf = [0u8; 1];
        (&s).read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"y");
        // This side can no longer write.
        assert!((&s).write_all(b"z").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn shutdown_stream_read_ends_only_the_reading_half() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = listen_at(&path).unwrap();
        let c = connect_at(&path).unwrap();
        let s = std::sync::Arc::new(accept(&listener).unwrap());
        (&c).write_all(b"x").unwrap();
        let (started, running) = std::sync::mpsc::channel();
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn({
            let s = std::sync::Arc::clone(&s);
            move || {
                let mut buf = [0u8; 1];
                (&*s).read_exact(&mut buf).unwrap();
                started.send(own_tid()).unwrap();
                done.send((&*s).read(&mut buf)).unwrap();
            }
        });
        wait_until_blocked(&running.recv_timeout(WAIT).unwrap());
        shutdown_stream_read(&s).unwrap();
        assert_eq!(
            result.recv_timeout(WAIT).expect("the read ends").unwrap(),
            0
        );
        assert!((&c).write_all(b"y").is_err());
        (&*s).write_all(b"z").unwrap();
        let mut buf = [0u8; 1];
        (&c).read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"z");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn shutdown_listener_wakes_a_blocked_accept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = std::sync::Arc::new(listen_at(&path).unwrap());
        let (started, running) = std::sync::mpsc::channel();
        let acceptor = std::thread::spawn({
            let l = std::sync::Arc::clone(&listener);
            move || {
                started.send(own_tid()).unwrap();
                accept(&l).map(|_| ())
            }
        });
        wait_until_blocked(&running.recv_timeout(WAIT).unwrap());
        shutdown_listener(&listener).unwrap();
        assert!(acceptor.join().unwrap().is_err());
    }

    #[test]
    fn listen_at_reports_a_bind_error_when_the_parent_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        let err = listen_at(&file.join("s.sock")).unwrap_err();
        assert!(matches!(
            err,
            PlatformError::Io {
                context: "bind",
                ..
            }
        ));
        assert!(file.exists());
    }
}
