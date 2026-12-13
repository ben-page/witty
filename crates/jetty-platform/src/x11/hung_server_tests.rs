//! [`server_time`](super::server_time), [`click_token`](super::click_token) and the session's raise against X
//! servers of our own on a Unix socket, never a real display: one that never answers, one that answers the setup and
//! then never replies, one that answers the atoms and then stops reading, and one that is gone. Every call ends
//! within [`X_DEADLINE`] and a margin.

use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, BackingStore, ConnectionExt as _, EventMask, ImageOrder, PropMode, Screen, Setup,
};
use x11rb::x11_utils::Serialize as _;

use super::bounded::Target;
use super::{Link, X_DEADLINE, X11Session, XDisplay, click_token_at, server_time_at};
use crate::keys::NoKeyTap;
use crate::{ActivationToken, PlatformError};

/// What a call may take past the deadline: scheduling slack on a loaded test machine.
const MARGIN: Duration = Duration::from_secs(2);

/// How a fake server answers the one connection it accepts.
#[derive(Clone, Copy)]
enum Answer {
    /// Reads and answers nothing.
    Nothing,
    /// Answers the connection setup (one screen), then reads requests and answers none.
    SetupOnly,
    /// Answers the setup and the session's four `InternAtom` requests, then reads nothing more until the test ends
    /// ([`FakeServer::join`]), so the client's socket fills.
    AtomsThenDeaf,
}

/// `InternAtom`'s opcode.
const INTERN_ATOM: u8 = 16;

/// A fake X server on a socket in a directory of its own; its thread ends when the client closes the connection.
struct FakeServer {
    _dir: tempfile::TempDir,
    path: PathBuf,
    thread: JoinHandle<()>,
    /// Dropped by [`join`](Self::join): a deaf server reads again from then on.
    release: mpsc::Sender<()>,
}

impl FakeServer {
    fn start(answer: Answer) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("x");
        let listener = UnixListener::bind(&path).expect("bind");
        let (release, released) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            if let Answer::SetupOnly | Answer::AtomsThenDeaf = answer {
                read_setup_request(&mut stream);
                stream.write_all(&setup_reply()).expect("setup reply");
            }
            if let Answer::AtomsThenDeaf = answer {
                answer_atoms(&mut stream, 4);
                let _ = released.recv();
            }
            // Read until the client hangs up, answering nothing.
            let mut buf = [0u8; 4096];
            while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        Self {
            _dir: dir,
            path,
            thread,
            release,
        }
    }

    fn target(&self) -> Target {
        target(&self.path)
    }

    /// Waits for the server's thread: it ends once the client closed its connection.
    fn join(self) {
        drop(self.release);
        self.thread.join().expect("the fake server panicked");
    }
}

fn target(path: &Path) -> Target {
    Target::unix(path.to_str().expect("a UTF-8 temp path"))
}

/// Reads the client's setup request: 12 bytes, then the authorization name and data, each padded to 4 bytes.
fn read_setup_request(stream: &mut UnixStream) {
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).expect("setup request");
    let len = |at: usize| {
        let n = usize::from(if head[0] == b'l' {
            u16::from_le_bytes([head[at], head[at + 1]])
        } else {
            u16::from_be_bytes([head[at], head[at + 1]])
        });
        n.div_ceil(4) * 4
    };
    let mut auth = vec![0u8; len(6) + len(8)];
    stream
        .read_exact(&mut auth)
        .expect("setup request's authorization");
}

/// Reads requests (in the host's byte order) and answers each `InternAtom` with a distinct atom, until it has
/// answered `count` of them.
fn answer_atoms(stream: &mut UnixStream, count: usize) {
    let mut sequence = 0u16;
    let mut answered = 0;
    while answered < count {
        let mut head = [0u8; 4];
        stream.read_exact(&mut head).expect("request header");
        let units = usize::from(u16::from_ne_bytes([head[2], head[3]]));
        let mut body = vec![0u8; units.saturating_sub(1) * 4];
        stream.read_exact(&mut body).expect("request body");
        sequence += 1;
        if head[0] == INTERN_ATOM {
            let mut reply = [0u8; 32];
            reply[0] = 1;
            reply[2..4].copy_from_slice(&sequence.to_ne_bytes());
            reply[8..12].copy_from_slice(&(0x100 + u32::from(sequence)).to_ne_bytes());
            stream.write_all(&reply).expect("InternAtom reply");
            answered += 1;
        }
    }
}

/// A successful setup with one screen, in the host's byte order (the order x11rb's request names).
fn setup_reply() -> Vec<u8> {
    let screen = Screen {
        root: 0x100,
        default_colormap: 0x20,
        white_pixel: 0xff_ffff,
        black_pixel: 0,
        current_input_masks: EventMask::NO_EVENT,
        width_in_pixels: 640,
        height_in_pixels: 480,
        width_in_millimeters: 160,
        height_in_millimeters: 120,
        min_installed_maps: 1,
        max_installed_maps: 1,
        root_visual: 0x21,
        backing_stores: BackingStore::NOT_USEFUL,
        save_unders: false,
        root_depth: 24,
        allowed_depths: Vec::new(),
    };
    let mut setup = Setup {
        status: 1,
        protocol_major_version: 11,
        protocol_minor_version: 0,
        length: 0,
        release_number: 1,
        resource_id_base: 0x0020_0000,
        resource_id_mask: 0x001f_ffff,
        motion_buffer_size: 0,
        maximum_request_length: 0xffff,
        image_byte_order: ImageOrder::LSB_FIRST,
        bitmap_format_bit_order: ImageOrder::LSB_FIRST,
        bitmap_format_scanline_unit: 32,
        bitmap_format_scanline_pad: 32,
        min_keycode: 8,
        max_keycode: 255,
        vendor: b"jetty".to_vec(),
        pixmap_formats: Vec::new(),
        roots: vec![screen],
    };
    // The length counts the 4-byte units after the first 8 bytes.
    let units = (setup.serialize().len() - 8) / 4;
    setup.length = u16::try_from(units).expect("a small setup");
    setup.serialize()
}

/// Runs `call` on a thread of its own and returns its result and how long it took; fails the test, rather than
/// hanging it, when no result comes within the deadline and the margin.
fn bounded<T: Send + 'static>(
    call: impl FnOnce() -> Result<T, PlatformError> + Send + 'static,
) -> (Result<T, PlatformError>, Duration) {
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    thread::spawn(move || {
        let _ = tx.send(call());
    });
    let result = rx
        .recv_timeout(X_DEADLINE + MARGIN)
        .unwrap_or_else(|_| panic!("no result within {:?}", X_DEADLINE + MARGIN));
    (result, start.elapsed())
}

#[test]
fn a_server_that_never_answers_times_out() {
    let server = FakeServer::start(Answer::Nothing);
    let target = server.target();
    let (result, took) = bounded(move || click_token_at(&target, "Jetty"));
    assert!(result.is_err(), "a token from a silent server: {result:?}");
    assert!(
        took >= X_DEADLINE,
        "gave up after {took:?}, before the deadline"
    );
    server.join();
}

#[test]
fn a_server_that_stalls_after_the_setup_times_out() {
    let server = FakeServer::start(Answer::SetupOnly);
    let target = server.target();
    let (result, took) = bounded(move || server_time_at(&target));
    let err = result.expect_err("a time from a stalled server");
    assert!(
        !matches!(
            &err,
            PlatformError::X11 {
                context: "connect",
                ..
            }
        ),
        "the setup was answered, so the stall is after it: {err}"
    );
    assert!(
        took >= X_DEADLINE,
        "gave up after {took:?}, before the deadline"
    );
    server.join();
}

#[test]
fn a_closed_socket_fails_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("x");
    drop(UnixListener::bind(&path).expect("bind"));
    let target = target(&path);
    let (result, took) = bounded(move || click_token_at(&target, "Jetty"));
    assert!(result.is_err(), "a token from a closed socket: {result:?}");
    assert!(took < X_DEADLINE / 2, "a refused connection took {took:?}");
}

#[test]
fn after_a_raise_times_out_the_next_fails_at_once() {
    let server = FakeServer::start(Answer::AtomsThenDeaf);
    let target = server.target();
    let (result, _) = bounded(move || {
        let link = Link::open(&target, None, Instant::now() + X_DEADLINE)?;
        // Fill the socket: the server reads no more, so the writes stop at a short deadline of their own.
        link.conn
            .stream()
            .bound(Instant::now() + Duration::from_millis(100));
        let data = vec![0u8; 32 * 1024];
        let filled = (0..1000).any(|_| {
            link.conn
                .change_property(
                    PropMode::APPEND,
                    link.window,
                    link.atoms._JETTY_SERVER_TIME,
                    AtomEnum::STRING,
                    8,
                    32 * 1024,
                    &data,
                )
                .map(drop)
                .and_then(|()| link.conn.flush())
                .is_err()
        });
        assert!(filled, "the socket never filled");
        let mut session = X11Session {
            link: Some(link),
            display: XDisplay {
                connection: None,
                screen: 0,
            },
            window: 0x0020_0001,
            no_keys: NoKeyTap,
        };
        let token = ActivationToken::new("test_TIME42").expect("a valid token");
        let first = session.raise(&token);
        let start = Instant::now();
        let second = session.raise(&token);
        Ok((first, second, start.elapsed(), session.link.is_none()))
    });
    let (first, second, took, dropped) = result.expect("the session opened");
    assert!(first.is_err(), "a raise on a full socket: {first:?}");
    assert!(dropped, "the session kept the timed-out connection");
    assert!(second.is_err(), "a raise after the timeout: {second:?}");
    assert!(took < X_DEADLINE / 2, "the second raise took {took:?}");
    server.join();
}
