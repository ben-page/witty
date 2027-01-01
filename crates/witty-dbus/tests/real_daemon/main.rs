//! Against a real `dbus-daemon`: each test starts a private daemon on a socket in its own temporary directory and
//! never touches the user's session bus. Run with `cargo test -p witty-dbus -- --ignored --test-threads=1`.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossbeam_channel::unbounded;
use witty_dbus::{
    AppIdentity, BusAddress, Connection, Expiry, MatchRule, MenuItem, Message, Notification,
    NotificationEvent, Notifications, Properties, Reply, RequestNameReply, Signature,
    StatusNotifier, TrayEvent, TrayModel, Value, name_has_owner, name_owner_changes,
    parse_addresses, release_name, request_name, tray_host_changes, tray_host_present,
};

const WAIT: Duration = Duration::from_secs(5);

/// The application's identity on the bus.
fn identity() -> AppIdentity {
    AppIdentity {
        name: "Example App".into(),
        notification_icon: "org.example.app".into(),
        desktop_entry: "org.example.App".into(),
        item_id: "example-app".into(),
        item_title: "Example App".into(),
        click_label: "Open".into(),
    }
}

/// A private `dbus-daemon`, killed and its directory removed when dropped.
struct Daemon {
    child: Child,
    dir: PathBuf,
    address: String,
}

impl Daemon {
    fn start() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!(
            "witty-dbus-test-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let child = match Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .arg(format!("--address=unix:dir={}", dir.display()))
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                panic!("dbus-daemon runs: {e}");
            }
        };
        // The guard exists before anything else can panic, so a failure below still kills the daemon.
        let mut daemon = Self {
            child,
            dir,
            address: String::new(),
        };
        // Read the printed address on a thread, so a daemon that prints nothing fails the test in bounded time
        // (killing the daemon ends the read).
        let stdout = daemon.child.stdout.take().expect("a piped stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let read = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = tx.send(read);
        });
        let line = rx
            .recv_timeout(WAIT)
            .expect("dbus-daemon printed its address in time")
            .expect("reading dbus-daemon's address");
        line.trim().clone_into(&mut daemon.address);
        assert!(
            daemon.address.starts_with("unix:"),
            "address: {:?}",
            daemon.address
        );
        daemon
    }

    /// The uid the daemon expects: ours, read from the directory we created.
    fn uid(&self) -> u32 {
        std::fs::metadata(&self.dir).unwrap().uid()
    }

    fn connect(&self) -> Connection {
        let addresses = parse_addresses(&self.address).unwrap();
        let Some(BusAddress::UnixPath(path)) = addresses.first() else {
            panic!("expected a path address: {}", self.address);
        };
        assert!(path.starts_with(&self.dir), "the daemon is private");
        Connection::over(UnixStream::connect(path).unwrap(), self.uid()).unwrap()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

mod bus;
mod notifications;
mod sni;
