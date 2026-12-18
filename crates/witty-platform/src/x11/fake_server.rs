//! A fake X server on a Unix socket of its own, never a real display, for the tests that talk to one.

use std::io::{Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, BackingStore, ClientMessageEvent, ConnectionExt as _, EventMask, ImageOrder,
    PropMode, Screen, Setup,
};
use x11rb::x11_utils::{Serialize as _, TryParse as _};

use super::bounded::Target;
use super::{Link, X_DEADLINE};
use crate::PlatformError;

/// What a call may take past the deadline: scheduling slack on a loaded test machine.
pub(super) const MARGIN: Duration = Duration::from_secs(2);

/// How a fake server answers a connection: one answer per connection, in order ([`FakeServer::start_each`]).
#[derive(Clone, Copy)]
pub(super) enum Answer {
    /// Reads and answers nothing.
    Nothing,
    /// Answers the connection setup (one screen), then reads requests and answers none.
    SetupOnly,
    /// Answers the setup and the session's four `InternAtom` requests, then reads nothing more until the test ends
    /// ([`FakeServer::join`]), so the client's socket fills ([`fill`]).
    AtomsThenDeaf,
    /// Answers the setup and the session's four `InternAtom` requests, but shuts its reading side before the last
    /// reply: on Linux that shuts the client's sending side, so the session opens and its next write (a raise) fails
    /// at once (`EPIPE`). The window the open made was written with the atoms, before the shutdown. The connection
    /// stays open until the test ends ([`FakeServer::join`]).
    AtomsThenRefuse,
    /// Answers the setup, then every `InternAtom` with `atom` and every `GetSelectionOwner` with `owner`, until the
    /// client hangs up, recording what it was asked ([`FakeServer::join_seen`]). Also the recording server a
    /// session reconnects to.
    Compositing { atom: u32, owner: u32 },
}

/// What a fake server was asked: the connections it accepted, and what its [`Answer::Compositing`] connections were
/// asked.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// The number of connections accepted.
    pub(super) connections: usize,
    /// Every name `InternAtom` was asked for.
    pub(super) names: Vec<String>,
    /// The opcode of every request, in order.
    pub(super) opcodes: Vec<u8>,
    /// The window and server time in every 32-bit activation message.
    pub(super) activations: Vec<(u32, u32)>,
    /// The `only_if_exists` flag of every `InternAtom`.
    pub(super) only_if_exists: Vec<bool>,
    /// The selection atom of every `GetSelectionOwner`.
    pub(super) selections: Vec<u32>,
}

/// `InternAtom`'s opcode.
const INTERN_ATOM: u8 = 16;

/// `GetSelectionOwner`'s opcode.
pub(super) const GET_SELECTION_OWNER: u8 = 23;

/// A fake X server on a socket in a directory of its own: it serves one connection per answer, in order, each on a
/// thread of its own; each thread ends when its client closes the connection.
pub(super) struct FakeServer {
    _dir: tempfile::TempDir,
    path: PathBuf,
    thread: JoinHandle<()>,
    /// Dropped by [`join_seen`](Self::join_seen): a deaf or refusing connection reads again from then on.
    release: Vec<mpsc::Sender<()>>,
    /// Set by [`join_seen`](Self::join_seen): the connection accepted next is its wake-up, not a client.
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Seen>>,
}

impl FakeServer {
    pub(super) fn start(answer: Answer) -> Self {
        Self::start_each(vec![answer])
    }

    /// Serves one connection per answer, in order.
    pub(super) fn start_each(answers: Vec<Answer>) -> Self {
        Self::serve(answers, 1)
    }

    /// As [`start`](Self::start), the setup naming `screens` screens.
    pub(super) fn start_with_screens(answer: Answer, screens: usize) -> Self {
        Self::serve(vec![answer], screens)
    }

    fn serve(answers: Vec<Answer>, screens: usize) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("x");
        let listener = UnixListener::bind(&path).expect("bind");
        let (release, released): (Vec<_>, Vec<_>) =
            answers.iter().map(|_| mpsc::channel::<()>()).unzip();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let seen = Arc::new(Mutex::new(Seen::default()));
        let recorded = Arc::clone(&seen);
        let thread = thread::spawn(move || {
            let mut served = Vec::new();
            for (answer, released) in answers.into_iter().zip(released) {
                let (stream, _) = listener.accept().expect("accept");
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                recorded
                    .lock()
                    .expect("the fake server's record")
                    .connections += 1;
                let recorded = Arc::clone(&recorded);
                served.push(thread::spawn(move || {
                    answer_connection(stream, answer, screens, &released, &recorded);
                }));
            }
            for connection in served {
                connection
                    .join()
                    .expect("a fake server's connection panicked");
            }
        });
        Self {
            _dir: dir,
            path,
            thread,
            release,
            stop,
            seen,
        }
    }

    pub(super) fn target(&self) -> Target {
        target(&self.path)
    }

    /// Waits for the server's threads: each ends once its client closed its connection.
    pub(super) fn join(self) {
        self.join_seen();
    }

    /// As [`join`](Self::join), returning what the server was asked. Releases every deaf connection, and wakes an
    /// accept still pending (fewer connections came than answers) by connecting once itself, which is not counted.
    pub(super) fn join_seen(self) -> Seen {
        drop(self.release);
        self.stop.store(true, Ordering::SeqCst);
        // Once every answer has had its connection, no accept is pending: the wake-up waits in the listen queue,
        // never accepted, until the listener closes.
        let _ = UnixStream::connect(&self.path);
        self.thread.join().expect("the fake server panicked");
        std::mem::take(&mut *self.seen.lock().expect("the fake server's record"))
    }
}

/// Answers one connection as `answer` says; a deaf or refusing one waits for `released` to end before it reads again.
fn answer_connection(
    mut stream: UnixStream,
    answer: Answer,
    screens: usize,
    released: &mpsc::Receiver<()>,
    seen: &Mutex<Seen>,
) {
    if let Answer::SetupOnly
    | Answer::AtomsThenDeaf
    | Answer::AtomsThenRefuse
    | Answer::Compositing { .. } = answer
    {
        read_setup_request(&mut stream);
        stream
            .write_all(&setup_reply(screens))
            .expect("setup reply");
    }
    if let Answer::Compositing { atom, owner } = answer {
        answer_compositing(&mut stream, atom, owner, seen);
    }
    if let Answer::AtomsThenDeaf = answer {
        answer_atoms(&mut stream, 4, false);
        let _ = released.recv();
    }
    if let Answer::AtomsThenRefuse = answer {
        answer_atoms(&mut stream, 4, true);
        // Held open: a close would end the client's reads too.
        let _ = released.recv();
    }
    // Read until the client hangs up, answering nothing.
    let mut buf = [0u8; 4096];
    while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
}

/// Fills `link`'s socket on a server that reads no more ([`Answer::AtomsThenDeaf`]): writes until a write stops at a
/// short deadline of its own, so the next request on it waits for the socket.
pub(super) fn fill(link: &Link) {
    link.conn
        .stream()
        .bound(Instant::now() + Duration::from_millis(100));
    let data = vec![0u8; 32 * 1024];
    let filled = (0..1000).any(|_| {
        link.conn
            .change_property(
                PropMode::APPEND,
                link.window,
                link.atoms._WITTY_SERVER_TIME,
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
/// answered `count` of them; with `refuse`, shuts its reading side before the last reply, so the client's writes
/// fail from then on.
fn answer_atoms(stream: &mut UnixStream, count: usize, refuse: bool) {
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
            answered += 1;
            if refuse && answered == count {
                stream
                    .shutdown(Shutdown::Read)
                    .expect("shut the reading side");
            }
            stream.write_all(&reply).expect("InternAtom reply");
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
            x11rb::protocol::xproto::SEND_EVENT_REQUEST => {
                // SendEvent starts with the destination and event mask. Only the activation
                // message uses 32-bit fields. Startup notifications use 8-bit chunks.
                let (event, _) = ClientMessageEvent::try_parse(&body[8..]).unwrap();
                if event.format == 32 {
                    record
                        .activations
                        .push((event.window, event.data.as_data32()[1]));
                }
                continue;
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
        vendor: b"witty".to_vec(),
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
    bounded_for(1, call)
}

/// As [`bounded`], for a call that waits out the deadline up to `deadlines` times.
pub(super) fn bounded_for<T: Send + 'static>(
    deadlines: u32,
    call: impl FnOnce() -> Result<T, PlatformError> + Send + 'static,
) -> (Result<T, PlatformError>, Duration) {
    let budget = X_DEADLINE * deadlines + MARGIN;
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    thread::spawn(move || {
        let _ = tx.send(call());
    });
    let result = rx
        .recv_timeout(budget)
        .unwrap_or_else(|_| panic!("no result within {budget:?}"));
    (result, start.elapsed())
}
