//! Connections to the X server on which every blocking step ends by a deadline: the socket's connect, the
//! connection setup, and every wait of x11rb's `RustConnection` for the socket to be readable or writable (each
//! request, reply and event), which goes through [`BoundedStream::poll`]. Past the deadline a wait fails with
//! [`io::ErrorKind::TimedOut`], which x11rb returns as the failing call's error.
//!
//! Bound: every step ends by the deadline. The name lookup for a display on a TCP host and the read of the
//! authorization file (`XAUTHORITY`, else `~/.Xauthority`) run on a thread of their own ([`within`]); a late one is
//! left to finish, which may be long (a lookup in an NSS module) or for good (a read on a hung hard mount); each try
//! abandons at most one thread, and the session's tries are paced by its backoff.

use std::cell::Cell;
use std::io::{self, IoSlice};
use std::net::TcpStream;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, socket_with};
use x11rb::reexports::x11rb_protocol::parse_display::{ConnectAddress, parse_display};
use x11rb::reexports::x11rb_protocol::xauth::get_auth;
use x11rb::rust_connection::{DefaultStream, PollMode, RustConnection, Stream};
use x11rb::utils::RawFdContainer;

use super::lookup::{tcp_addresses, within};
use super::x11_error;
use crate::PlatformError;

/// How long a connect waits between tries while the server's listen queue is full.
const BACKLOG_RETRY: Duration = Duration::from_millis(5);

/// Where an X display is: the addresses to try in order, the display's number (for its authorization) and its
/// default screen.
#[derive(Clone)]
pub(super) struct Target {
    addresses: Vec<Address>,
    display: u16,
    screen: usize,
}

/// One address of an X server.
#[derive(Clone)]
enum Address {
    /// A host name or address, and a port.
    Tcp(String, u16),
    /// A Unix socket: on Linux the abstract name first, then the path.
    Unix(String),
}

impl Target {
    /// The display `display` names (`None`: `DISPLAY`), resolved as x11rb resolves it.
    pub(super) fn parse(display: Option<&str>) -> Result<Self, PlatformError> {
        let parsed = parse_display(display).map_err(|e| x11_error("display", &e))?;
        let addresses = parsed
            .connect_instruction()
            .filter_map(|address| match address {
                ConnectAddress::Hostname(host, port) => Some(Address::Tcp(host.to_owned(), port)),
                ConnectAddress::Socket(path) => Some(Address::Unix(path)),
                _ => None,
            })
            .collect();
        Ok(Self {
            addresses,
            display: parsed.display,
            screen: parsed.screen.into(),
        })
    }

    /// Display 0, screen 0, on the Unix socket at `path` alone.
    #[cfg(test)]
    pub(super) fn unix(path: &str) -> Self {
        Self {
            addresses: vec![Address::Unix(path.to_owned())],
            display: 0,
            screen: 0,
        }
    }

    /// Display 0, screen 0, on the TCP host `host` and port `port` alone.
    #[cfg(test)]
    pub(super) fn tcp(host: &str, port: u16) -> Self {
        Self {
            addresses: vec![Address::Tcp(host.to_owned(), port)],
            display: 0,
            screen: 0,
        }
    }
}

/// Connects to `target` and completes the connection setup by `deadline`; the connection's stream keeps the
/// deadline ([`BoundedStream::bound`] moves it). Returns the connection and the display's default screen.
pub(super) fn connect(
    target: &Target,
    deadline: Instant,
) -> Result<(RustConnection<BoundedStream>, usize), PlatformError> {
    let mut last = None;
    for address in &target.addresses {
        match open(address, deadline) {
            Ok((stream, (family, peer))) => {
                // As x11rb's own connect: with no usable authorization entry, try without one.
                let display = target.display;
                let (name, data) = within(deadline, move || get_auth(family, &peer, display))
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let stream = BoundedStream {
                    inner: stream,
                    deadline: Cell::new(deadline),
                };
                let conn = RustConnection::connect_to_stream_with_auth_info(
                    stream,
                    target.screen,
                    name,
                    data,
                )
                .map_err(|e| x11_error("connect", &e))?;
                return Ok((conn, target.screen));
            }
            Err(e) => last = Some(e),
        }
    }
    Err(match last {
        Some(e) => x11_error("connect", &e),
        None => PlatformError::X11 {
            context: "connect",
            message: "the display names no address to connect to".to_owned(),
        },
    })
}

/// A connected stream to `address`, made by `deadline`, and its peer for the authorization lookup.
fn open(
    address: &Address,
    deadline: Instant,
) -> io::Result<(
    DefaultStream,
    (x11rb::reexports::x11rb_protocol::xauth::Family, Vec<u8>),
)> {
    match address {
        Address::Tcp(host, port) => {
            let mut last = None;
            for addr in tcp_addresses(host, *port, deadline)
                .map_err(|e| io::Error::new(e.kind(), format!("looking up {host}: {e}")))?
            {
                let left = time_left(deadline)?;
                match TcpStream::connect_timeout(&addr, left) {
                    Ok(stream) => return DefaultStream::from_tcp_stream(stream),
                    Err(e) => last = Some(e),
                }
            }
            Err(last.unwrap_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("{host} has no address"))
            }))
        }
        Address::Unix(path) => {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            if let Ok(stream) = SocketAddrUnix::new_abstract_name(path.as_bytes())
                .map_err(io::Error::from)
                .and_then(|addr| connect_unix(&addr, deadline))
            {
                return DefaultStream::from_unix_stream(stream);
            }
            let addr = SocketAddrUnix::new(path.as_str())?;
            DefaultStream::from_unix_stream(connect_unix(&addr, deadline)?)
        }
    }
}

/// A non-blocking connect to the Unix socket `addr`, done by `deadline`: tried again while the server's listen
/// queue is full (`EAGAIN`), and waited for while in progress.
fn connect_unix(addr: &SocketAddrUnix, deadline: Instant) -> io::Result<UnixStream> {
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    loop {
        match rustix::net::connect(&fd, addr) {
            Ok(()) => return Ok(UnixStream::from(fd)),
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => std::thread::sleep(time_left(deadline)?.min(BACKLOG_RETRY)),
            Err(Errno::INPROGRESS) => {
                if !wait(&fd, PollFlags::OUT, deadline)? {
                    return Err(timed_out());
                }
                rustix::net::sockopt::socket_error(&fd)??;
                return Ok(UnixStream::from(fd));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// x11rb's stream with a deadline on its waits: [`poll`](Stream::poll) waits at most until the deadline and then
/// fails with [`io::ErrorKind::TimedOut`]. Reads and writes are x11rb's own, and never block.
pub(super) struct BoundedStream {
    inner: DefaultStream,
    deadline: Cell<Instant>,
}

impl BoundedStream {
    /// Moves the deadline to `deadline`, for the calls that follow.
    pub(super) fn bound(&self, deadline: Instant) {
        self.deadline.set(deadline);
    }
}

impl Stream for BoundedStream {
    /// Waits until the stream is ready for `mode`, at most until the deadline. Past it, a stream that is ready
    /// still reports so (a check that does not wait), so a drop's final flush still sends what it can.
    fn poll(&self, mode: PollMode) -> io::Result<()> {
        let mut flags = PollFlags::empty();
        if mode.readable() {
            flags |= PollFlags::IN;
        }
        if mode.writable() {
            flags |= PollFlags::OUT;
        }
        if wait(&self.inner, flags, self.deadline.get())? {
            Ok(())
        } else {
            Err(timed_out())
        }
    }

    fn read(&self, buf: &mut [u8], fd_storage: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.inner.read(buf, fd_storage)
    }

    fn write(&self, buf: &[u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.inner.write(buf, fds)
    }

    fn write_vectored(
        &self,
        bufs: &[IoSlice<'_>],
        fds: &mut Vec<RawFdContainer>,
    ) -> io::Result<usize> {
        self.inner.write_vectored(bufs, fds)
    }
}

/// Waits until `fd` is ready for `flags` (or hung up or errored, so the next read or write reports it), at most
/// until `deadline`; `false` when the deadline passed first. Interrupted waits are retried with the time left.
fn wait(fd: impl AsFd, flags: PollFlags, deadline: Instant) -> io::Result<bool> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout = Timespec {
            tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(left.subsec_nanos()),
        };
        let mut fds = [PollFd::new(&fd, flags)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(n) => return Ok(n > 0),
            Err(Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// The time left until `deadline`; an error once it has passed.
fn time_left(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(timed_out())
    } else {
        Ok(left)
    }
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the X server did not answer in time",
    )
}
