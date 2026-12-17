//! Packet sockets that carry descriptors (`SOCK_SEQPACKET`, Linux): the keeper's socket. One `sendmsg` is one
//! message with its descriptors, so a message and its fds arrive together or not at all, and no reader has to
//! pair descriptors with byte ranges. Every descriptor received is close-on-exec, so none leaks into a program
//! spawned later (a PTY master copy in a shell would keep its PTY open).

use std::io;
use std::io::{IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::io::Errno;
use rustix::net::{
    AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
    SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags, SocketType,
    accept_with, bind, connect, listen, recvmsg, sendmsg, socket_with, socketpair,
    sockopt::socket_peercred,
};

use crate::PlatformError;

/// How many connections may wait to be accepted.
const BACKLOG: i32 = 16;

/// The most descriptors one packet can carry (the kernel's `SCM_MAX_FD`).
pub const SCM_MAX_FD: usize = 253;

/// A listening packet socket bound to a path. Dropping it removes the file, as [`Listener`](crate::Listener)
/// does; after a crash the file stays, and [`seq_listen_at`] replaces it once a connect is refused.
#[derive(Debug)]
pub struct SeqListener {
    fd: OwnedFd,
    path: PathBuf,
}

/// A connected packet socket: one [`send_with_fds`] is one [`recv_with_fds`] on the other side. Close-on-exec.
#[derive(Debug)]
pub struct SeqStream(OwnedFd);

impl AsFd for SeqListener {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl AsFd for SeqStream {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// The stream's socket, to send as a descriptor (the other end of a [`seq_pair`], say).
impl From<SeqStream> for OwnedFd {
    fn from(s: SeqStream) -> Self {
        s.0
    }
}

/// A connected packet socket received as a descriptor (an end of a [`seq_pair`] passed by `SCM_RIGHTS`). Nothing
/// checks the descriptor: a send or receive on one that is no packet socket fails.
impl From<OwnedFd> for SeqStream {
    fn from(fd: OwnedFd) -> Self {
        Self(fd)
    }
}

impl Drop for SeqListener {
    fn drop(&mut self) {
        // Already gone (someone removed it) is fine; nothing else can be done about a failure here.
        let _ = std::fs::remove_file(&self.path);
    }
}

impl SeqListener {
    /// Waits for the next connection. The stream is close-on-exec. Interrupted waits (EINTR) are retried.
    ///
    /// # Errors
    /// Any other `accept` failure.
    pub fn accept(&self) -> io::Result<SeqStream> {
        retry(|| accept_with(&self.fd, SocketFlags::CLOEXEC)).map(SeqStream)
    }
}

impl SeqStream {
    /// The effective user id of the peer process (`SO_PEERCRED`), recorded by the kernel at `connect` (for
    /// the connecting side's peer, at `listen`).
    ///
    /// # Errors
    /// The `getsockopt` failed.
    pub fn peer_uid(&self) -> io::Result<u32> {
        Ok(socket_peercred(&self.0)?.uid.as_raw())
    }

    /// The process id of the peer (`SO_PEERCRED`), recorded by the kernel at `connect` or `listen`: the
    /// process may have exited since and the pid been reused, so open a [`ProcessHandle`](crate::ProcessHandle)
    /// on it right away and check it before acting on it.
    ///
    /// # Errors
    /// The `getsockopt` failed.
    pub fn peer_pid(&self) -> io::Result<u32> {
        let pid = socket_peercred(&self.0)?.pid.as_raw_pid();
        u32::try_from(pid)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "negative peer pid"))
    }

    /// Shuts the connection down `how`, for every copy of the socket. Reading shut: a read here returns
    /// end-of-file, and the peer's sends fail (`EPIPE`). Writing shut: sends here fail, and the peer reads
    /// end-of-file once it has read what was sent before.
    ///
    /// # Errors
    /// The `shutdown` failed (not connected, say).
    pub fn shutdown(&self, how: std::net::Shutdown) -> io::Result<()> {
        let how = match how {
            std::net::Shutdown::Read => rustix::net::Shutdown::Read,
            std::net::Shutdown::Write => rustix::net::Shutdown::Write,
            std::net::Shutdown::Both => rustix::net::Shutdown::Both,
        };
        Ok(rustix::net::shutdown(&self.0, how)?)
    }
}

/// Runs `call` again for as long as it fails with EINTR.
fn retry<T>(mut call: impl FnMut() -> Result<T, Errno>) -> io::Result<T> {
    loop {
        match call() {
            Err(Errno::INTR) => {}
            other => return other.map_err(io::Error::from),
        }
    }
}

fn seq_socket() -> io::Result<OwnedFd> {
    Ok(socket_with(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?)
}

fn raw_connect(path: &Path) -> io::Result<SeqStream> {
    let addr = SocketAddrUnix::new(path)?;
    let fd = seq_socket()?;
    retry(|| connect(&fd, &addr))?;
    Ok(SeqStream(fd))
}

fn bind_listen(path: &Path) -> io::Result<OwnedFd> {
    let addr = SocketAddrUnix::new(path)?;
    let fd = seq_socket()?;
    bind(&fd, &addr)?;
    listen(&fd, BACKLOG)?;
    Ok(fd)
}

/// A connect that failed this way finds no live listener: the file is stale.
fn is_stale(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
    )
}

/// Binds a listening packet socket at `path`, as [`listen_at`](crate::listen_at) binds the server's: if the
/// path is in use, a connect is tried; success means another process listens there
/// ([`PlatformError::AlreadyRunning`]); a refused connect or a missing file means the file is stale, so it is
/// removed and the bind retried once. Any other connect error is returned. Callers that may race another
/// start-up hold a lock first (bind and listen are separate steps).
///
/// # Errors
/// [`PlatformError::AlreadyRunning`] or an I/O error with the path.
pub fn seq_listen_at(path: &Path) -> Result<SeqListener, PlatformError> {
    let fd = match bind_listen(path) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            match raw_connect(path) {
                Ok(_) => {
                    return Err(PlatformError::AlreadyRunning {
                        path: path.to_path_buf(),
                    });
                }
                Err(e) if is_stale(&e) => {}
                Err(e) => return Err(PlatformError::io("probe", path, e)),
            }
            std::fs::remove_file(path).map_err(|e| PlatformError::io("remove stale", path, e))?;
            bind_listen(path).map_err(|e| PlatformError::io("bind", path, e))?
        }
        Err(e) => return Err(PlatformError::io("bind", path, e)),
    };
    Ok(SeqListener {
        fd,
        path: path.to_path_buf(),
    })
}

/// Connects a packet socket to the listener at `path`. The caller checks [`SeqStream::peer_uid`] before
/// trusting the peer.
///
/// # Errors
/// An I/O error with the path.
pub fn seq_connect_at(path: &Path) -> Result<SeqStream, PlatformError> {
    raw_connect(path).map_err(|e| PlatformError::io("connect", path, e))
}

/// Two connected packet sockets, close-on-exec, bound to no path: what one end sends, the other receives, with its
/// descriptors. The keeper makes one per upgrade and hands an end to each server.
///
/// # Errors
/// The `socketpair` failed (out of descriptors, say).
pub fn seq_pair() -> io::Result<(SeqStream, SeqStream)> {
    let (a, b) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?;
    Ok((SeqStream(a), SeqStream(b)))
}

/// Sends `bytes` and `fds` as one packet. The descriptors stay open here; the receiver gets its own copies.
/// A closed peer is an error (`EPIPE`), never a `SIGPIPE`.
///
/// # Errors
/// `InvalidInput` for empty `bytes` (the receiver reads a packet of zero bytes as the peer closing), or the
/// `sendmsg` failure (`EMSGSIZE` for a packet larger than the socket takes).
pub fn send_with_fds(s: &SeqStream, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<()> {
    send_flagged(s, bytes, fds, SendFlags::NOSIGNAL)
}

/// As [`send_with_fds`], but never waits: `Ok(false)` when the socket's buffer is full (the peer has not read
/// enough), and then nothing was sent. `Ok(true)` once the kernel has taken the packet: from then on it is the
/// receiver's, descriptors included, even if this process dies before the receiver reads it.
///
/// # Errors
/// As [`send_with_fds`].
pub fn try_send_with_fds(s: &SeqStream, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<bool> {
    match send_flagged(s, bytes, fds, SendFlags::NOSIGNAL | SendFlags::DONTWAIT) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(e) => Err(e),
    }
}

/// Sends `bytes` and `fds` as one packet with `flags`.
fn send_flagged(
    s: &SeqStream,
    bytes: &[u8],
    fds: &[BorrowedFd<'_>],
    flags: SendFlags,
) -> io::Result<()> {
    if bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "an empty packet reads as the peer closing",
        ));
    }
    let mut space = vec![MaybeUninit::uninit(); control_space(fds.len())];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !fds.is_empty() && !control.push(SendAncillaryMessage::ScmRights(fds)) {
        return Err(io::Error::other("the descriptors do not fit their buffer"));
    }
    let iov = [IoSlice::new(bytes)];
    let sent = retry(|| sendmsg(&s.0, &iov, &mut control, flags))?;
    if sent == bytes.len() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "a packet was sent in part",
        ))
    }
}

/// The control buffer's size for `n` descriptors (none for none).
fn control_space(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        rustix::cmsg_space!(ScmRights(n))
    }
}

/// Receives one packet into `buf` with at most `max_fds` descriptors (a limit over [`SCM_MAX_FD`] is read as
/// that), each close-on-exec (`MSG_CMSG_CLOEXEC`). Zero bytes and no descriptors means the peer closed.
/// Interrupted waits (EINTR) are retried.
///
/// # Errors
/// `InvalidData` when the packet was longer than `buf` or carried more than `max_fds` descriptors: the
/// packet is dropped and every descriptor it carried is closed. Otherwise the `recvmsg` failure.
pub fn recv_with_fds(
    s: &SeqStream,
    buf: &mut [u8],
    max_fds: usize,
) -> io::Result<(usize, Vec<OwnedFd>)> {
    let max_fds = max_fds.min(SCM_MAX_FD);
    let mut space = vec![MaybeUninit::uninit(); control_space(max_fds)];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let mut iov = [IoSliceMut::new(buf)];
    let msg = retry(|| recvmsg(&s.0, &mut iov, &mut control, RecvFlags::CMSG_CLOEXEC))?;
    // Take every descriptor first, so an error below drops (closes) them; the kernel closes any that did
    // not fit the buffer.
    let mut fds = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(received) = message {
            fds.extend(received);
        }
    }
    if msg.flags.contains(ReturnFlags::TRUNC) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a packet longer than the buffer",
        ));
    }
    if msg.flags.contains(ReturnFlags::CTRUNC) || fds.len() > max_fds {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a packet with more descriptors than allowed",
        ));
    }
    Ok((msg.bytes, fds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlatformError, own_euid, wait_readable};
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::net::{AddressFamily, SocketType};
    use rustix::pipe::{PipeFlags, pipe_with};
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};

    /// A connected pair, as `accept` and `seq_connect_at` give.
    fn pair() -> (SeqStream, SeqStream) {
        seq_pair().unwrap()
    }

    /// A pair is two connected packet sockets, close-on-exec, that keep packet boundaries and carry descriptors;
    /// either end, passed on as a descriptor and taken back as a stream, still talks to the other.
    #[test]
    fn a_seq_pair_is_connected_and_its_ends_travel() {
        let (one, other) = seq_pair().unwrap();
        for end in [&one, &other] {
            let flags = rustix::io::fcntl_getfd(end).unwrap();
            assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
        }
        let (reader, writer) = pipe();
        send_with_fds(&one, b"one", &[writer.as_fd()]).unwrap();
        let mut buf = [0u8; 8];
        let (n, fds) = recv_with_fds(&other, &mut buf, 1).unwrap();
        assert_eq!((&buf[..n], fds.len()), (&b"one"[..], 1));
        drop((writer, fds));
        assert!(
            writers_closed(reader),
            "the descriptor is a copy of the pipe's write end"
        );

        // An end handed over as a descriptor (as the keeper hands one to each server) is the same socket.
        let other = SeqStream::from(OwnedFd::from(other));
        send_with_fds(&other, b"back", &[]).unwrap();
        let (n, _) = recv_with_fds(&one, &mut buf, 0).unwrap();
        assert_eq!(&buf[..n], b"back");
    }

    /// A close-on-exec pipe, so a test running beside this one that spawns never inherits it.
    fn pipe() -> (OwnedFd, OwnedFd) {
        pipe_with(PipeFlags::CLOEXEC).unwrap()
    }

    /// True once every copy of the pipe's write end is closed: the read end reads end-of-file.
    fn writers_closed(r: OwnedFd) -> bool {
        assert!(wait_readable(&r, Some(Duration::from_secs(5))).unwrap());
        File::from(r).read(&mut [0u8; 1]).unwrap() == 0
    }

    /// A packet the kernel has taken is the receiver's, descriptors included: the sender closing its socket and its
    /// own copies (a server killed right after a send) loses nothing.
    #[test]
    fn a_packet_sent_survives_its_senders_close() {
        let (tx, rx) = pair();
        let (r, w) = pipe();
        assert!(try_send_with_fds(&tx, b"kept", &[w.as_fd()]).unwrap());
        drop((tx, w));
        let mut buf = [0u8; 8];
        let (n, fds) = recv_with_fds(&rx, &mut buf, 1).unwrap();
        assert_eq!(&buf[..n], b"kept");
        let [fd]: [OwnedFd; 1] = fds.try_into().unwrap();
        File::from(fd).write_all(b"through").unwrap();
        let mut got = [0u8; 7];
        File::from(r).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"through");
    }

    /// A packet sent before a shutdown of both ways is still read, then the end.
    #[test]
    fn a_packet_sent_before_a_shutdown_is_still_read() {
        let (tx, rx) = pair();
        assert!(try_send_with_fds(&tx, b"last", &[]).unwrap());
        tx.shutdown(std::net::Shutdown::Both).unwrap();
        let mut buf = [0u8; 8];
        let (n, _) = recv_with_fds(&rx, &mut buf, 0).unwrap();
        assert_eq!(&buf[..n], b"last");
        assert_eq!(recv_with_fds(&rx, &mut buf, 0).unwrap().0, 0, "the end");
    }

    /// Waits until the peer's reset reached `s`. A program another test starts holds a copy of the peer's end between
    /// its fork and its `exec`, so dropping that end may not be its last close yet.
    fn wait_for_reset(s: &SeqStream) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut fds = [PollFd::new(s, PollFlags::empty())];
            let left = deadline.saturating_duration_since(Instant::now());
            let n = poll(&mut fds, Some(&left.try_into().unwrap())).unwrap();
            assert_eq!(n, 1, "the peer never closed");
            // The hangup may show a moment before the error.
            if fds[0].revents().contains(PollFlags::ERR) {
                return;
            }
        }
    }

    /// A peer that closes with a packet unread resets the connection: the next read fails with `ECONNRESET`, once,
    /// ahead of what the peer sent before it closed. A reader that takes the reset for the end loses that.
    #[test]
    fn a_reset_comes_once_before_the_packets_already_sent() {
        let (tx, rx) = pair();
        send_with_fds(&rx, b"unread", &[]).unwrap();
        assert!(try_send_with_fds(&tx, b"last", &[]).unwrap());
        drop(tx);
        wait_for_reset(&rx);
        let mut buf = [0u8; 8];
        let reset = recv_with_fds(&rx, &mut buf, 0).unwrap_err();
        assert_eq!(reset.kind(), io::ErrorKind::ConnectionReset);
        let (n, _) = recv_with_fds(&rx, &mut buf, 0).unwrap();
        assert_eq!(&buf[..n], b"last");
        assert_eq!(recv_with_fds(&rx, &mut buf, 0).unwrap().0, 0, "the end");
    }

    /// A send that would wait for the peer to read says so instead: `Ok(false)`, nothing sent.
    #[test]
    fn a_send_that_would_wait_returns_false() {
        let (tx, _rx) = pair();
        // The socket's buffer is finite: a peer that never reads fills it long before this bound.
        let full = (0..1_000_000).any(|_| !try_send_with_fds(&tx, b"fill", &[]).unwrap());
        assert!(full, "every send was taken");
    }

    #[test]
    fn fds_and_bytes_arrive_together() {
        let (tx, rx) = pair();
        let (r, w) = pipe();
        send_with_fds(&tx, b"hi", &[w.as_fd()]).unwrap();
        drop(w);
        let mut buf = [0u8; 16];
        let (n, fds) = recv_with_fds(&rx, &mut buf, 2).unwrap();
        assert_eq!(&buf[..n], b"hi");
        let [fd]: [OwnedFd; 1] = fds.try_into().unwrap();
        File::from(fd).write_all(b"through").unwrap();
        let mut got = [0u8; 7];
        File::from(r).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"through");
    }

    #[test]
    fn received_fds_are_close_on_exec() {
        let (tx, rx) = pair();
        let (r, w) = pipe();
        send_with_fds(&tx, b"x", &[r.as_fd(), w.as_fd()]).unwrap();
        let (_, fds) = recv_with_fds(&rx, &mut [0u8; 4], 2).unwrap();
        assert_eq!(fds.len(), 2);
        for fd in &fds {
            let flags = rustix::io::fcntl_getfd(fd).unwrap();
            assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
        }
    }

    #[test]
    fn a_shutdown_of_reading_fails_the_peers_sends_only() {
        let (a, b) = pair();
        a.shutdown(std::net::Shutdown::Read).unwrap();
        assert!(
            send_with_fds(&b, b"x", &[]).is_err(),
            "the peer still sends"
        );
        send_with_fds(&a, b"still", &[]).unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(
            recv_with_fds(&b, &mut buf, 0).unwrap().0,
            5,
            "the peer still reads"
        );
    }

    #[test]
    fn a_shutdown_ends_both_ways() {
        let (a, b) = pair();
        send_with_fds(&a, b"last", &[]).unwrap();
        a.shutdown(std::net::Shutdown::Both).unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(
            recv_with_fds(&b, &mut buf, 0).unwrap().0,
            4,
            "what was sent before"
        );
        assert_eq!(
            recv_with_fds(&b, &mut buf, 0).unwrap().0,
            0,
            "then end-of-file"
        );
        assert_eq!(
            recv_with_fds(&a, &mut buf, 0).unwrap().0,
            0,
            "a read here ends"
        );
        assert!(
            send_with_fds(&b, b"x", &[]).is_err(),
            "the peer can no longer send"
        );
    }

    /// A caller's limit past what one packet can carry (`SCM_MAX_FD`) is read as that: its control buffer is
    /// sized for 253 descriptors, never for the limit asked.
    #[test]
    fn a_limit_past_what_a_packet_carries_is_clamped() {
        let (tx, rx) = pair();
        let (_r, w) = pipe();
        send_with_fds(&tx, b"one", &[w.as_fd()]).unwrap();
        let (n, fds) = recv_with_fds(&rx, &mut [0u8; 16], usize::MAX).unwrap();
        assert_eq!((n, fds.len()), (3, 1));
    }

    #[test]
    fn too_many_fds_is_an_error_and_closes_them() {
        let (tx, rx) = pair();
        let (r, w) = pipe();
        send_with_fds(&tx, b"three", &[w.as_fd(), w.as_fd(), w.as_fd()]).unwrap();
        drop(w);
        let err = recv_with_fds(&rx, &mut [0u8; 16], 2).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(writers_closed(r), "a received copy is still open");
    }

    #[test]
    fn a_truncated_packet_is_an_error_and_closes_its_fds() {
        let (tx, rx) = pair();
        let (r, w) = pipe();
        send_with_fds(&tx, b"0123456789", &[w.as_fd()]).unwrap();
        drop(w);
        let err = recv_with_fds(&rx, &mut [0u8; 4], 1).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(writers_closed(r), "a received copy is still open");
    }

    #[test]
    fn packets_keep_their_boundaries() {
        let (tx, rx) = pair();
        send_with_fds(&tx, b"one", &[]).unwrap();
        send_with_fds(&tx, b"two!", &[]).unwrap();
        let mut buf = [0u8; 16];
        let (n, fds) = recv_with_fds(&rx, &mut buf, 0).unwrap();
        assert_eq!((&buf[..n], fds.len()), (&b"one"[..], 0));
        let (n, _) = recv_with_fds(&rx, &mut buf, 0).unwrap();
        assert_eq!(&buf[..n], b"two!");
    }

    #[test]
    fn an_empty_packet_is_refused() {
        // A receiver reads zero bytes as the peer closing, so none is ever sent.
        let (tx, _rx) = pair();
        let err = send_with_fds(&tx, b"", &[]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_closed_peer_reads_as_zero_bytes() {
        let (tx, rx) = pair();
        drop(tx);
        let (n, fds) = recv_with_fds(&rx, &mut [0u8; 4], 2).unwrap();
        assert_eq!((n, fds.len()), (0, 0));
        // Sending to a closed peer is an error, not a SIGPIPE.
        assert!(send_with_fds(&rx, b"x", &[]).is_err());
    }

    #[test]
    fn peer_uid_is_ours() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.sock");
        let listener = seq_listen_at(&path).unwrap();
        let c = seq_connect_at(&path).unwrap();
        let s = listener.accept().unwrap();
        assert_eq!(c.peer_uid().unwrap(), own_euid());
        assert_eq!(s.peer_uid().unwrap(), own_euid());
        assert_eq!(c.peer_pid().unwrap(), std::process::id());
        assert_eq!(s.peer_pid().unwrap(), std::process::id());
        send_with_fds(&c, b"ping", &[]).unwrap();
        let mut buf = [0u8; 8];
        let (n, _) = recv_with_fds(&s, &mut buf, 0).unwrap();
        assert_eq!(&buf[..n], b"ping");
        let flags = rustix::io::fcntl_getfd(&s).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
    }

    #[test]
    fn a_live_seq_listener_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.sock");
        let _first = seq_listen_at(&path).unwrap();
        assert!(matches!(
            seq_listen_at(&path),
            Err(PlatformError::AlreadyRunning { .. })
        ));
    }

    #[test]
    fn a_stale_seq_socket_is_replaced_and_a_dropped_listener_removes_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.sock");
        // A crashed keeper leaves its socket file behind: bound, not listening, so a connect is refused.
        let stale = rustix::net::socket(AddressFamily::UNIX, SocketType::SEQPACKET, None).unwrap();
        rustix::net::bind(&stale, &rustix::net::SocketAddrUnix::new(&path).unwrap()).unwrap();
        let listener = seq_listen_at(&path).unwrap();
        assert!(seq_connect_at(&path).is_ok());
        drop(listener);
        assert!(!path.exists());
        assert!(matches!(
            seq_connect_at(&path),
            Err(PlatformError::Io { .. })
        ));
    }
}
