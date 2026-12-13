//! [`server_time`](super::server_time) and [`click_token`](super::click_token) against X servers of our own on a
//! Unix socket, never a real display: one that never answers, one that answers the setup and then never replies,
//! and one that is gone. Every call ends within [`X_DEADLINE`] and a margin.

use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use x11rb::protocol::xproto::{BackingStore, EventMask, ImageOrder, Screen, Setup};
use x11rb::x11_utils::Serialize as _;

use super::bounded::Target;
use super::{X_DEADLINE, click_token_at, server_time_at};
use crate::PlatformError;

/// What a call may take past the deadline: scheduling slack on a loaded test machine.
const MARGIN: Duration = Duration::from_secs(2);

/// How a fake server answers the one connection it accepts.
#[derive(Clone, Copy)]
enum Answer {
    /// Reads and answers nothing.
    Nothing,
    /// Answers the connection setup (one screen), then reads requests and answers none.
    SetupOnly,
}

/// A fake X server on a socket in a directory of its own; its thread ends when the client closes the connection.
struct FakeServer {
    _dir: tempfile::TempDir,
    path: PathBuf,
    thread: JoinHandle<()>,
}

impl FakeServer {
    fn start(answer: Answer) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("x");
        let listener = UnixListener::bind(&path).expect("bind");
        let thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            if let Answer::SetupOnly = answer {
                read_setup_request(&mut stream);
                stream.write_all(&setup_reply()).expect("setup reply");
            }
            // Read until the client hangs up, answering nothing.
            let mut buf = [0u8; 4096];
            while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        Self {
            _dir: dir,
            path,
            thread,
        }
    }

    fn target(&self) -> Target {
        target(&self.path)
    }

    /// Waits for the server's thread: it ends once the client closed its connection.
    fn join(self) {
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
