//! Name lookups and file reads that end by a deadline. An IP literal and `localhost` never reach the resolver; any
//! other name is resolved on a thread of its own ([`within`]), waited for until the deadline. A late lookup is
//! abandoned and left to finish: it may outlast glibc's `timeout` times `attempts` (an NSS module such as sssd, LDAP
//! or mdns has its own waits), and a file read on a hung hard NFS mount may never return. Each try abandons at most
//! one thread, and the session paces its tries by its backoff.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs as _};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Instant;

/// Runs `call` on a thread of its own, named `witty-x11-lookup`, and returns its result, waiting at most until
/// `deadline`. Past it, fails with [`io::ErrorKind::TimedOut`] and leaves the thread to finish alone; a deadline
/// already past fails the same way and spawns nothing. A call that panics is an error.
pub(super) fn within<T: Send + 'static>(
    deadline: Instant,
    call: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    if deadline <= Instant::now() {
        return Err(timed_out());
    }
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("witty-x11-lookup".into())
        .spawn(move || {
            let _ = tx.send(call());
        })
        .map_err(|e| io::Error::new(e.kind(), format!("cannot start the call's thread: {e}")))?;
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => Err(timed_out()),
        Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("the call panicked")),
    }
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the call did not finish by its deadline",
    )
}

/// The socket addresses of `host` on `port`, by the system's lookup, ending by `deadline`.
pub(super) fn tcp_addresses(
    host: &str,
    port: u16,
    deadline: Instant,
) -> io::Result<Vec<SocketAddr>> {
    tcp_addresses_with(host, port, deadline, |host, port| {
        Ok((host.as_str(), port).to_socket_addrs()?.collect())
    })
}

/// [`tcp_addresses`] with `lookup` for the names that need one. An IP literal (in one pair of brackets or none) is
/// that address, and `localhost` (any case) is the loopback, IPv4 then IPv6; neither calls `lookup`.
fn tcp_addresses_with(
    host: &str,
    port: u16,
    deadline: Instant,
    lookup: impl FnOnce(String, u16) -> io::Result<Vec<SocketAddr>> + Send + 'static,
) -> io::Result<Vec<SocketAddr>> {
    let bare = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(vec![
            SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port),
            SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port),
        ]);
    }
    let host = host.to_owned();
    within(deadline, move || lookup(host, port))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::super::X_DEADLINE;
    use super::super::fake_server::{MARGIN, bounded};
    use super::{tcp_addresses_with, within};
    use crate::PlatformError;

    const PORT: u16 = 6011;

    fn never_called(_: String, _: u16) -> io::Result<Vec<SocketAddr>> {
        Err(io::Error::other("the resolver was called"))
    }

    fn later() -> Instant {
        Instant::now() + X_DEADLINE
    }

    #[test]
    fn an_ip_literal_is_never_looked_up() {
        for (text, ip) in [
            ("192.168.1.111", "192.168.1.111"),
            ("::1", "::1"),
            ("[::1]", "::1"),
            ("::127.0.0.1", "::127.0.0.1"),
        ] {
            let got = tcp_addresses_with(text, PORT, later(), never_called);
            let want: IpAddr = ip.parse().expect("an address");
            assert_eq!(
                got.expect(text),
                vec![SocketAddr::new(want, PORT)],
                "{text}"
            );
        }
    }

    #[test]
    fn localhost_is_the_loopback_without_a_lookup() {
        let loopback = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), PORT),
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), PORT),
        ];
        for host in ["localhost", "LocalHost"] {
            let got = tcp_addresses_with(host, PORT, later(), never_called);
            assert_eq!(got.expect(host), loopback, "{host}");
        }
        for host in ["localhost.", "my.localhost"] {
            let (tx, rx) = mpsc::channel();
            let got = tcp_addresses_with(host, PORT, later(), move |name, _| {
                let _ = tx.send(name);
                Ok(Vec::new())
            });
            assert!(got.expect(host).is_empty(), "{host}");
            assert_eq!(
                rx.recv_timeout(MARGIN).expect("the resolver was called"),
                host
            );
        }
    }

    #[test]
    fn a_lookup_that_never_answers_times_out_by_the_deadline() {
        let (release, blocked) = mpsc::channel::<()>();
        let (result, _) = bounded(move || {
            let start = Instant::now();
            let deadline = start + X_DEADLINE;
            let got = tcp_addresses_with("example.invalid", PORT, deadline, move |_, _| {
                let _ = blocked.recv();
                Ok(Vec::new())
            });
            let took = start.elapsed();
            let kind = got.expect_err("a lookup that never answers").kind();
            assert!(took >= deadline - start, "ended early, after {took:?}");
            assert!(took < X_DEADLINE + MARGIN, "ended late, after {took:?}");
            Ok::<_, PlatformError>(kind)
        });
        drop(release);
        assert_eq!(result.expect("measured"), io::ErrorKind::TimedOut);
    }

    #[test]
    fn a_lookup_that_answers_in_time_gives_its_addresses() {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7)), PORT);
        let got = tcp_addresses_with("a.example", PORT, later(), move |name, port| {
            assert_eq!((name.as_str(), port), ("a.example", PORT));
            Ok(vec![addr])
        });
        assert_eq!(got.expect("answered"), vec![addr]);
    }

    #[test]
    fn a_lookup_that_panics_is_an_error_not_a_panic() {
        let got = within(later(), || -> io::Result<()> { panic!("a resolver bug") });
        let e = got.expect_err("a panicking call");
        assert!(e.to_string().contains("panicked"), "{e}");
    }

    #[test]
    fn a_passed_deadline_spawns_nothing() {
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now()
            .checked_sub(Duration::from_millis(1))
            .expect("an instant 1 ms ago");
        let got = within(deadline, move || {
            let _ = tx.send(());
            Ok(())
        });
        assert_eq!(got.expect_err("past").kind(), io::ErrorKind::TimedOut);
        assert!(rx.try_recv().is_err(), "the call ran");
    }
}
