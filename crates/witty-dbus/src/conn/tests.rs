//! Connecting to an address, the connection's serials and its pending calls.

use std::os::unix::net::UnixListener;

use super::*;

/// Long enough that only a hang reaches it.
const HANG: Duration = Duration::from_secs(20);
/// A limit for a connect that is meant to run out of time.
const SHORT: Duration = Duration::from_millis(100);

/// Fills the queue of `listener`, which `address` names: another connect waits. Returns what fills it.
fn fill(listener: &UnixListener, address: &BusAddress) -> UnixStream {
    // Linux lets one connection wait beyond the backlog.
    rustix::net::listen(listener, 0).unwrap();
    connect(address, HANG).unwrap()
}

/// Checks the limit against a full queue of `listener`, and a connect that waits for a place in it.
fn assert_limited(listener: &UnixListener, address: &BusAddress) {
    let waiting = fill(listener, address);
    let late = connect(address, SHORT);
    assert!(matches!(late, Err(DbusError::Timeout(_))), "{late:?}");

    // One is accepted, and then the two that wait: the abandoned one and this.
    thread::scope(|s| {
        let patient = s.spawn(|| connect(address, HANG));
        for _ in 0..3 {
            listener.accept().unwrap();
        }
        patient.join().unwrap().unwrap();
    });
    drop(waiting);
}

#[test]
fn a_bus_at_a_path_that_does_not_accept_is_given_up() {
    let path = std::env::temp_dir().join(format!("witty-dbus-full-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    assert_limited(&listener, &BusAddress::UnixPath(path.clone()));
    std::fs::remove_file(&path).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_bus_at_an_abstract_name_that_does_not_accept_is_given_up() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::SocketAddr;

    let name = format!("witty-dbus-full-{}", std::process::id()).into_bytes();
    let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name).unwrap());
    assert_limited(&listener.unwrap(), &BusAddress::UnixAbstract(name));
}

#[test]
fn serials_skip_zero() {
    let (shared, _peer) = Shared::for_test(u32::MAX);
    assert_eq!(shared.next_serial(), u32::MAX);
    assert_eq!(shared.next_serial(), 1);
}

#[cfg(feature = "testing")]
#[test]
fn a_timed_out_call_leaves_no_pending_entry() {
    let bus = crate::testing::FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    peer.handle("/svc", |_: &Message| crate::Reply::Ignore);
    let c = bus.connect();
    let mut m = Message::method_call("/svc", "Hold");
    m.destination = Some("org.example.Svc".into());
    let err = c.call(m, Duration::from_millis(50)).unwrap_err();
    assert!(matches!(err, DbusError::Timeout(_)), "{err:?}");
    assert!(lock(&c.shared().state).pending.is_empty());
}
