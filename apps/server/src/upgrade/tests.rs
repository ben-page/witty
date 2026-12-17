use std::fs::{File, Permissions};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};

use witty_platform::{PlatformError, connect_at};
use tempfile::TempDir;

use super::*;

/// What a child the older server forked still holds: a lock, or a listening socket.
enum Holder {
    Lock(File),
    Socket(UnixListener),
}

impl Holder {
    fn lock(lock: &impl AsFd) -> Self {
        Self::Lock(File::from(
            lock.as_fd().try_clone_to_owned().expect("copy the lock"),
        ))
    }

    /// Lets go of it for every copy: another test of this binary may be between its own `fork` and `exec` right now,
    /// so closing this copy alone would not always free it.
    fn let_go(self) {
        match self {
            Self::Lock(file) => file.unlock().expect("unlock"),
            Self::Socket(listener) => UnixStream::from(OwnedFd::from(listener))
                .shutdown(std::net::Shutdown::Both)
                .expect("stop listening"),
        }
    }
}

/// A server's folders in a temporary folder.
struct Folders {
    root: TempDir,
}

impl Folders {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir()
            .expect("tempdir");
        Self { root }
    }

    fn dir(&self) -> &Path {
        self.root.path()
    }

    fn socket(&self) -> PathBuf {
        self.dir().join("server.sock")
    }

    fn state(&self) -> PathBuf {
        self.dir().join("state")
    }

    fn hold_server_lock(&self) -> Holder {
        Holder::lock(&lock_server(self.dir()).expect("server lock"))
    }

    fn hold_state_lock(&self) -> Holder {
        Holder::lock(&lock_state(&self.state()).expect("state lock"))
    }

    fn hold_socket(&self) -> Holder {
        Holder::Socket(UnixListener::bind(self.socket()).expect("server socket"))
    }

    fn hold_hook_socket(&self) -> Holder {
        Holder::Socket(UnixListener::bind(self.dir().join(HOOK_SOCKET)).expect("hook socket"))
    }

    fn bind(&self, mut pause: impl FnMut(Duration) -> bool) -> anyhow::Result<Listeners> {
        bind_within(self.dir(), &self.socket(), &self.state(), &mut pause)
    }
}

/// Whether `e` was caused by another holder of the state folder's lock.
fn is_state_in_use(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|cause| matches!(cause.downcast_ref(), Some(PlatformError::StateInUse { .. })))
}

#[test]
fn bind_waits_for_every_holder_in_turn() {
    let folders = Folders::new();
    let mut holders = vec![
        folders.hold_server_lock(),
        folders.hold_state_lock(),
        folders.hold_socket(),
        folders.hold_hook_socket(),
    ]
    .into_iter();
    let mut pauses = 0;
    let bound = folders
        .bind(|_| {
            pauses += 1;
            // What the pauses before this one freed is the new server's by now.
            if pauses > 1 {
                assert!(lock_server(folders.dir()).is_err(), "pause {pauses}");
            }
            if pauses > 2 {
                assert!(lock_state(&folders.state()).is_err(), "pause {pauses}");
            }
            if pauses > 3 {
                assert!(connect_at(&folders.socket()).is_ok(), "pause {pauses}");
            }
            holders.next().expect("a holder left").let_go();
            true
        })
        .expect("bind");
    assert!(bound.hooks.is_some());
    assert!(bound.locks.is_some());
    assert_eq!(pauses, 4);
}

#[test]
fn an_answering_socket_does_not_end_the_wait() {
    let folders = Folders::new();
    let mut holders = vec![folders.hold_server_lock(), folders.hold_socket()];
    let mut pauses = 0;
    folders
        .bind(|_| {
            pauses += 1;
            if pauses == 3 {
                holders.drain(..).for_each(Holder::let_go);
            }
            true
        })
        .expect("bind");
    assert_eq!(pauses, 3);
}

#[test]
fn a_state_lock_held_to_the_deadline_is_an_error() {
    let folders = Folders::new();
    let _holder = folders.hold_state_lock();
    let mut pauses = 0;
    let e = folders
        .bind(|_| {
            pauses += 1;
            pauses < 3
        })
        .err()
        .expect("the state folder is in use");
    assert!(is_state_in_use(&e), "{e:#}");
    assert_eq!(pauses, 3);
    assert!(!folders.socket().exists(), "the server socket was bound");
}

#[test]
fn the_holders_share_one_deadline() {
    let folders = Folders::new();
    let mut server_lock = Some(folders.hold_server_lock());
    let _state_lock = folders.hold_state_lock();
    let mut pauses = 0;
    let e = folders
        .bind(|_| {
            pauses += 1;
            if pauses == 4 {
                server_lock.take().expect("held until now").let_go();
            }
            pauses < 5
        })
        .err()
        .expect("the state folder is in use");
    assert!(is_state_in_use(&e), "{e:#}");
    assert_eq!(pauses, 5);
}

#[test]
fn without_its_hook_socket_the_server_still_binds() {
    let folders = Folders::new();
    let _holder = folders.hold_hook_socket();
    let mut pauses = 0;
    let bound = folders
        .bind(|_| {
            pauses += 1;
            pauses < 3
        })
        .expect("bind");
    assert!(bound.hooks.is_none());
    assert!(bound.locks.is_some());
    assert_eq!(pauses, 3);
}

#[test]
fn without_a_state_folder_to_lock_the_server_binds_at_once() {
    let folders = Folders::new();
    std::fs::write(folders.state(), "not a folder").expect("write");
    let bound = folders.bind(|_| panic!("nothing is held")).expect("bind");
    assert!(bound.hooks.is_some());
    assert!(bound.locks.is_none(), "no state lock to hand over");
}
