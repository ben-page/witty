//! A fake X server on a Unix socket of its own, never a real display, for the tests that talk to one.

use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use x11rb::protocol::xproto::{BackingStore, EventMask, ImageOrder, Screen, Setup};
use x11rb::x11_utils::Serialize as _;

use super::X_DEADLINE;
use super::bounded::Target;
use crate::PlatformError;

/// What a call may take past the deadline: scheduling slack on a loaded test machine.
pub(super) const MARGIN: Duration = Duration::from_secs(2);

/// How a fake server answers the one connection it accepts.
#[derive(Clone, Copy)]
pub(super) enum Answer {
    /// Reads and answers nothing.
    Nothing,
    /// Answers the connection setup (one screen), then reads requests and answers none.
    SetupOnly,
    /// Answers the setup and the session's four `InternAtom` requests, then reads nothing more until the test ends
    /// ([`FakeServer::join`]), so the client's socket fills.
    AtomsThenDeaf,
    /// Answers the setup, then every `InternAtom` with `atom` and every `GetSelectionOwner` with `owner`, until the
    /// client hangs up, recording what it was asked ([`FakeServer::join_seen`]).
    Compositing { atom: u32, owner: u32 },
}

/// What a [`Answer::Compositing`] server was asked.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// Every name `InternAtom` was asked for.
    pub(super) names: Vec<String>,
    /// The opcode of every request, in order.
    pub(super) opcodes: Vec<u8>,
    /// The `only_if_exists` flag of every `InternAtom`.
    pub(super) only_if_exists: Vec<bool>,
    /// The selection atom of every `GetSelectionOwner`.
    pub(super) selections: Vec<u32>,
}

/// `InternAtom`'s opcode.
const INTERN_ATOM: u8 = 16;

/// `GetSelectionOwner`'s opcode.
pub(super) const GET_SELECTION_OWNER: u8 = 23;

/// A fake X server on a socket in a directory of its own; its thread ends when the client closes the connection.
pub(super) struct FakeServer {
    _dir: tempfile::TempDir,
    path: PathBuf,
    thread: JoinHandle<()>,
    /// Dropped by [`join`](Self::join): a deaf server reads again from then on.
    release: mpsc::Sender<()>,
    seen: Arc<Mutex<Seen>>,
}

impl FakeServer {
    pub(super) fn start(answer: Answer) -> Self {
        Self::start_with_screens(answer, 1)
    }

    /// As [`start`](Self::start), the setup naming `screens` screens.
    pub(super) fn start_with_screens(answer: Answer, screens: usize) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("x");
        let listener = UnixListener::bind(&path).expect("bind");
        let (release, released) = mpsc::channel::<()>();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let recorded = Arc::clone(&seen);
        let thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            if let Answer::SetupOnly | Answer::AtomsThenDeaf | Answer::Compositing { .. } = answer {
                read_setup_request(&mut stream);
                stream
                    .write_all(&setup_reply(screens))
                    .expect("setup reply");
            }
            if let Answer::Compositing { atom, owner } = answer {
                answer_compositing(&mut stream, atom, owner, &recorded);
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
            seen,
        }
    }

    pub(super) fn target(&self) -> Target {
        target(&self.path)
    }

    /// Waits for the server's thread: it ends once the client closed its connection.
    pub(super) fn join(self) {
        self.join_seen();
    }

    /// As [`join`](Self::join), returning what the server was asked.
    pub(super) fn join_seen(self) -> Seen {
        drop(self.release);
        self.thread.join().expect("the fake server panicked");
        std::mem::take(&mut *self.seen.lock().expect("the fake server's record"))
    }
}

pub(super) fn target(path: &Path) -> Target {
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

/// Reads requests until the client hangs up, answering `InternAtom` with `atom` and `GetSelectionOwner` with
/// `owner`, and recording each.
fn answer_compositing(stream: &mut UnixStream, atom: u32, owner: u32, seen: &Mutex<Seen>) {
    let mut sequence = 0u16;
    loop {
        let mut head = [0u8; 4];
        if stream.read_exact(&mut head).is_err() {
            return;
        }
        let units = usize::from(u16::from_ne_bytes([head[2], head[3]]));
        let mut body = vec![0u8; units.saturating_sub(1) * 4];
        if stream.read_exact(&mut body).is_err() {
            return;
        }
        sequence += 1;
        let mut record = seen.lock().expect("the fake server's record");
        record.opcodes.push(head[0]);
        let mut reply = [0u8; 32];
        reply[0] = 1;
        reply[2..4].copy_from_slice(&sequence.to_ne_bytes());
        match head[0] {
            INTERN_ATOM => {
                record.only_if_exists.push(head[1] != 0);
                let len = usize::from(u16::from_ne_bytes([body[0], body[1]]));
                record
                    .names
                    .push(String::from_utf8_lossy(&body[4..4 + len]).into_owned());
                reply[8..12].copy_from_slice(&atom.to_ne_bytes());
            }
            GET_SELECTION_OWNER => {
                record
                    .selections
                    .push(u32::from_ne_bytes([body[0], body[1], body[2], body[3]]));
                reply[8..12].copy_from_slice(&owner.to_ne_bytes());
            }
            _ => continue,
        }
        drop(record);
        if stream.write_all(&reply).is_err() {
            return;
        }
    }
}

/// A successful setup with `screens` screens, in the host's byte order (the order x11rb's request names).
fn setup_reply(screens: usize) -> Vec<u8> {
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
        roots: vec![screen; screens],
    };
    // The length counts the 4-byte units after the first 8 bytes.
    let units = (setup.serialize().len() - 8) / 4;
    setup.length = u16::try_from(units).expect("a small setup");
    setup.serialize()
}

/// Runs `call` on a thread of its own and returns its result and how long it took; fails the test, rather than
/// hanging it, when no result comes within the deadline and the margin.
pub(super) fn bounded<T: Send + 'static>(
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
