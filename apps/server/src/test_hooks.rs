//! Triggers for the end-to-end tests, built only with the `test-hooks` feature (`cargo test` turns it on; a
//! shipped build never has it).
//!
//! `JETTY_TEST_PANIC_FILE=<path>`: the next terminal started while a file exists at `<path>` panics the router
//! instead, with no terminal to blame (a new tab's start blames none), once: the file is removed first. A server the
//! keeper restarts gets the same environment, and no file, so it starts terminals as usual.

use std::path::PathBuf;
use std::sync::Arc;

use jetty_core::TerminalId;
use jetty_term::ports::{PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner};

/// The environment variable naming the trigger file.
const PANIC_FILE: &str = "JETTY_TEST_PANIC_FILE";

/// `spawner`, panicking as `JETTY_TEST_PANIC_FILE` asks when it is set.
#[must_use]
pub fn spawner(spawner: Arc<dyn TerminalSpawner>) -> Arc<dyn TerminalSpawner> {
    match std::env::var_os(PANIC_FILE) {
        Some(file) => Arc::new(PanicOnSpawn {
            inner: spawner,
            file: PathBuf::from(file),
        }),
        None => spawner,
    }
}

/// A spawner whose start panics once while its trigger file exists.
struct PanicOnSpawn {
    inner: Arc<dyn TerminalSpawner>,
    file: PathBuf,
}

impl TerminalSpawner for PanicOnSpawn {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        assert!(
            std::fs::remove_file(&self.file).is_err(),
            "test hook: {PANIC_FILE} asked for a router panic"
        );
        self.inner.spawn(id, spec, sink)
    }

    #[cfg(unix)]
    fn adopt(
        &self,
        id: TerminalId,
        spec: jetty_term::ports::AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}
