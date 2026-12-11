//! Test ports: [`TestPort`], the one a test app holds (reads fed by the
//! test, saves kept, optionally over a real file), and [`FilePort`], a
//! port over a real [`SettingsFile`] that does not watch.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use jetty_config::{ConfigError, FileRead, SettingEdit, Settings, SettingsFile};

use super::SettingsPort;

/// A [`SettingsPort`] over a real file's thread, without the watch (a
/// watcher's reads of the test's own writes would arrive at times the test
/// does not control).
pub(crate) struct FilePort(SettingsFile);

impl FilePort {
    /// A port writing `path`, with `base` as the settings its reads load over.
    pub(crate) fn start(path: &Path, base: Settings, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self(
            SettingsFile::start_unwatched(path, base, jetty_config::SAVE_DELAY, wake)
                .expect("the writer starts"),
        )
    }

    /// Blocks until everything queued before now is done (see
    /// [`SettingsFile::settle`]).
    pub(crate) fn settle(&self) {
        self.0.settle();
    }
}

impl SettingsPort for FilePort {
    fn save(&self, edits: Vec<SettingEdit>) {
        self.0.save(edits);
    }
    fn save_now(&self, edits: Vec<SettingEdit>) -> bool {
        self.0.save_now(edits)
    }
    fn try_read(&self) -> Option<FileRead> {
        self.0.try_read()
    }
    fn is_pending(&self, key: &str) -> bool {
        self.0.is_pending(key)
    }
    fn take_errors(&self) -> Vec<ConfigError> {
        self.0.take_errors()
    }
    fn set_wake(&self, _: Box<dyn Fn() + Send + Sync>) {}
    fn is_running(&self) -> bool {
        self.0.is_running()
    }
}

/// What a [`TestPort`] shares with the handles the test keeps.
#[derive(Default)]
struct Shared {
    /// Reads the test fed, taken before the file's own.
    fed: Mutex<VecDeque<FileRead>>,
    /// Every edit given to `save`, in order.
    saved: Mutex<Vec<SettingEdit>>,
    /// Every batch given to `save_now`, in order.
    batches: Mutex<Vec<Vec<SettingEdit>>>,
    /// A real file behind the port, if the test attached one.
    file: Mutex<Option<FilePort>>,
    /// The file's own reads are held back (see [`TestPort::hold_file`]).
    held: AtomicBool,
    /// The port's thread has ended.
    stopped: AtomicBool,
    /// `save_now` says false while the port runs.
    refuses: AtomicBool,
    /// How many reads the app has taken, fed or the file's.
    taken: AtomicUsize,
    /// Saves stay pending until [`TestPort::write_saves`] (see
    /// [`TestPort::hold_saves`]).
    holds_saves: AtomicBool,
    /// The keys of the saves held pending.
    pending: Mutex<Vec<&'static str>>,
}

/// The port a test app holds. Clones share their state, so the test keeps a
/// handle after the app has the box.
#[derive(Clone, Default)]
pub(crate) struct TestPort(Arc<Shared>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("the test port's lock")
}

impl TestPort {
    /// Queues `read` as the file's thread's next read: after the reads
    /// already queued.
    pub(crate) fn send(&self, read: FileRead) {
        lock(&self.0.fed).push_back(read);
    }

    /// How many reads (fed or the file's) the app has taken so far.
    pub(crate) fn taken(&self) -> usize {
        self.0.taken.load(Ordering::SeqCst)
    }

    /// How many fed reads the app has not taken.
    pub(crate) fn unread(&self) -> usize {
        lock(&self.0.fed).len()
    }

    /// The edits given to `save` since the last call.
    pub(crate) fn take_saved(&self) -> Vec<SettingEdit> {
        std::mem::take(&mut lock(&self.0.saved))
    }

    /// The batches given to `save_now` since the last call.
    pub(crate) fn take_batches(&self) -> Vec<Vec<SettingEdit>> {
        std::mem::take(&mut lock(&self.0.batches))
    }

    /// The port's thread ending: nothing is written or read from now on
    /// (reads already fed can still be taken), and it is not running.
    pub(crate) fn stop(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
    }

    /// `save_now` answers false from now on while the port runs.
    pub(crate) fn refuse_saves(&self) {
        self.0.refuses.store(true, Ordering::SeqCst);
    }

    /// From now on a key given to `save` is pending until
    /// [`Self::write_saves`]: the write is queued and not yet done.
    pub(crate) fn hold_saves(&self) {
        self.0.holds_saves.store(true, Ordering::SeqCst);
    }

    /// The held saves are written: none is pending, and saves are no
    /// longer held.
    pub(crate) fn write_saves(&self) {
        self.0.holds_saves.store(false, Ordering::SeqCst);
        lock(&self.0.pending).clear();
    }

    /// Puts a real file behind the port: saves reach `path`, and its reads
    /// follow the fed ones.
    pub(crate) fn attach_file(
        &self,
        path: &Path,
        base: Settings,
        wake: Box<dyn Fn() + Send + Sync>,
    ) {
        *lock(&self.0.file) = Some(FilePort::start(path, base, wake));
    }

    /// Waits until the file has done everything queued before now.
    pub(crate) fn settle(&self) {
        if let Some(f) = lock(&self.0.file).as_ref() {
            f.settle();
        }
    }

    /// Holds the file's own reads back from the app: its answer to the Save
    /// in progress does not arrive until [`Self::release_file`].
    pub(crate) fn hold_file(&self) {
        self.0.held.store(true, Ordering::SeqCst);
    }

    /// Waits for the held answer and queues it after what was fed
    /// meanwhile, for the app's next frame to read.
    pub(crate) fn release_file(&self) {
        let read = {
            let file = lock(&self.0.file);
            let f = file.as_ref().expect("a file behind the port");
            f.settle();
            f.try_read().expect("the writer answers")
        };
        assert!(matches!(read, FileRead::Saved(_)), "{read:?}");
        self.send(read);
        self.0.held.store(false, Ordering::SeqCst);
    }

    /// Lets go of the file, which writes what it still has queued.
    pub(crate) fn close_file(&self) {
        drop(lock(&self.0.file).take());
    }
}

impl SettingsPort for TestPort {
    fn save(&self, edits: Vec<SettingEdit>) {
        lock(&self.0.saved).extend(edits.iter().cloned());
        if self.0.holds_saves.load(Ordering::SeqCst) {
            lock(&self.0.pending).extend(edits.iter().map(|e| e.key));
        }
        if let Some(f) = lock(&self.0.file).as_ref() {
            f.save(edits);
        }
    }

    fn save_now(&self, edits: Vec<SettingEdit>) -> bool {
        if !self.is_running() || self.0.refuses.load(Ordering::SeqCst) {
            return false;
        }
        lock(&self.0.batches).push(edits.clone());
        lock(&self.0.file)
            .as_ref()
            .is_none_or(|f| f.save_now(edits))
    }

    fn try_read(&self) -> Option<FileRead> {
        let read = lock(&self.0.fed).pop_front().or_else(|| {
            if self.0.held.load(Ordering::SeqCst) {
                return None;
            }
            lock(&self.0.file).as_ref().and_then(FilePort::try_read)
        });
        if read.is_some() {
            self.0.taken.fetch_add(1, Ordering::SeqCst);
        }
        read
    }

    fn is_pending(&self, key: &str) -> bool {
        lock(&self.0.pending).contains(&key)
            || lock(&self.0.file)
                .as_ref()
                .is_some_and(|f| f.is_pending(key))
    }

    fn take_errors(&self) -> Vec<ConfigError> {
        lock(&self.0.file)
            .as_ref()
            .map_or_else(Vec::new, FilePort::take_errors)
    }

    fn set_wake(&self, _: Box<dyn Fn() + Send + Sync>) {}

    fn is_running(&self) -> bool {
        !self.0.stopped.load(Ordering::SeqCst)
            && lock(&self.0.file).as_ref().is_none_or(FilePort::is_running)
    }
}
