//! The log lines a test causes.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, OnceLock};
use tracing::{Dispatch, Level};

/// Makes every log site keep asking which subscriber is current. Call it before the code under test can log, also in a
/// test that captures nothing: the fixtures do.
///
/// `tracing` decides once per log site whether anyone listens. While at most one subscriber is registered it asks the
/// current thread's only, so a site first reached by a test that captures nothing would be off for every later capture.
/// With two registered for good it asks them all.
pub(crate) fn init() {
    static KEPT: OnceLock<[Dispatch; 2]> = OnceLock::new();
    KEPT.get_or_init(|| [to(io::sink), to(io::sink)]);
}

/// Everything `f` logs on this thread down to `debug`, one line per event, and what `f` returns.
pub(crate) fn capture<T>(f: impl FnOnce() -> T) -> (T, String) {
    init();
    let lines = Lines::default();
    let sink = lines.clone();
    let returned = tracing::dispatcher::with_default(&to(move || sink.clone()), f);
    let bytes = lines.0.lock().unwrap().clone();
    (returned, String::from_utf8(bytes).unwrap())
}

/// A subscriber that writes each event to `writer`.
fn to<W: Write + 'static>(writer: impl Fn() -> W + Send + Sync + 'static) -> Dispatch {
    Dispatch::new(
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .with_ansi(false)
            .with_writer(writer)
            .finish(),
    )
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
