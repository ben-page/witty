//! The settings file's thread: saving the window's choices to the config
//! file, and every read of that file the window applies.
//!
//! The file work runs on its own thread, never the caller's. A change is
//! written `save_delay` after the last one, so a burst of changes writes
//! once. The same thread is the window's only reader of the file: the
//! watcher only signals ([`watch_changes`]), and every read, a reload's or a
//! Save's read-back, reaches the window as a [`FileRead`] from
//! [`SettingsFile::try_read`], in the order the reads were made. Reads never
//! overlap, so the last one the window applies is the newest file (#337). A
//! reload of our own write applies the values the window already shows; a
//! reload never saves, so there is no loop.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::load::load_with_defaults;
use super::watch::{Watcher, watch_changes};
use super::write::{LOCK_WAIT, Saved, update_settings};
use crate::ConfigError;
use crate::schema::edit_with_defaults;
use crate::schema::{FileRead, Loaded, SaveOutcome, SettingEdit, Settings};
use crate::{Installed, builtin_profiles};

/// How long after the last change the window's adapter has the file written
/// (the `save_delay` it gives [`SettingsFile::start`]).
pub const SAVE_DELAY: Duration = Duration::from_millis(500);

/// Called when a read is ready or a write failed, so the outcome reaches the
/// screen. It runs on the file's thread: it must not block.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// Changes queued or being written, per setting key.
#[derive(Default)]
struct Pending {
    counts: Mutex<HashMap<&'static str, usize>>,
}

impl Pending {
    fn add(&self, key: &'static str) {
        if let Ok(mut counts) = self.counts.lock() {
            *counts.entry(key).or_default() += 1;
        }
    }

    fn sub(&self, key: &'static str) {
        if let Ok(mut counts) = self.counts.lock()
            && let Some(n) = counts.get_mut(key)
        {
            *n = n.saturating_sub(1);
            if *n == 0 {
                counts.remove(key);
            }
        }
    }

    fn is_pending(&self, key: &str) -> bool {
        self.counts
            .lock()
            .is_ok_and(|counts| counts.get(key).is_some_and(|n| *n > 0))
    }
}

/// What the thread is asked to do.
enum Job {
    /// Choices, written after the save delay with the others.
    Change(Vec<SettingEdit>),
    /// A Save: written at once, then read back and answered.
    Batch(Vec<SettingEdit>),
    /// The watcher saw the file change: read it and send it at once.
    Reload,
    /// A scan sent by the server, and the client state directory.
    Discover(Installed, PathBuf),
    /// Answer when every job before this one is done.
    Barrier(mpsc::Sender<()>),
    /// The file is closing: write what is queued and end.
    Stop,
}

/// Writes setting changes to the config file on its own thread, reads the
/// file for the window ([`FileRead`]) and watches it for changes.
pub struct SettingsFile {
    tx: mpsc::Sender<Job>,
    reads: Mutex<mpsc::Receiver<FileRead>>,
    pending: Arc<Pending>,
    errors: Arc<Mutex<Vec<ConfigError>>>,
    thread: Option<JoinHandle<()>>,
    watcher: Option<Watcher>,
}

impl SettingsFile {
    /// Starts the `witty-config-write` thread and watches `path` for it.
    /// The thread's reads load over `base` (the settings the window started
    /// on), each later one over the one before. A change is written
    /// `save_delay` after the last one. `wake` is called on each read ready
    /// and when a write fails.
    ///
    /// A watch that cannot start is logged, not an error: the file is then
    /// saved but not reloaded live.
    ///
    /// # Errors
    /// [`ConfigError::Io`] if the thread cannot start.
    pub fn start(
        path: &Path,
        base: Settings,
        save_delay: Duration,
        wake: Box<dyn Fn() + Send + Sync>,
    ) -> Result<Self, ConfigError> {
        let mut file = Self::start_unwatched(path, base, save_delay, wake)?;
        file.watcher = watch_changes(path, file.reloader())
            .inspect_err(|e| tracing::warn!(error = %e, "settings will not reload live"))
            .ok();
        Ok(file)
    }

    /// [`Self::start`] without the watch: the file is read only after a Save
    /// asks for it. For tests, where a watcher's reads of the test's own
    /// writes would arrive at times the test does not control.
    ///
    /// # Errors
    /// [`ConfigError::Io`] if the thread cannot start.
    pub fn start_unwatched(
        path: &Path,
        base: Settings,
        save_delay: Duration,
        wake: Box<dyn Fn() + Send + Sync>,
    ) -> Result<Self, ConfigError> {
        let (tx, rx) = mpsc::channel::<Job>();
        let (reads_tx, reads) = mpsc::channel::<FileRead>();
        let errors = Arc::new(Mutex::new(Vec::new()));
        let pending = Arc::new(Pending::default());
        let worker = Worker {
            path: path.to_owned(),
            last: base,
            defaults: Settings::default(),
            scan: None,
            using_builtins: false,
            delay: save_delay,
            reads: reads_tx,
            wake: Arc::from(wake),
            errors: Arc::clone(&errors),
            pending: Arc::clone(&pending),
        };
        let thread = std::thread::Builder::new()
            .name("witty-config-write".to_owned())
            .spawn(move || worker.run(&rx))
            .map_err(|source| ConfigError::Io {
                path: path.to_owned(),
                source,
            })?;
        Ok(Self {
            tx,
            reads: Mutex::new(reads),
            errors,
            pending,
            thread: Some(thread),
            watcher: None,
        })
    }

    /// Queues a scan result. The worker updates the built-ins, appends new profiles
    /// to a configured list and reports the resulting file via [`FileRead::Discovered`].
    pub fn discover(&self, installed: Installed, state_dir: PathBuf) {
        let _ = self.tx.send(Job::Discover(installed, state_dir));
    }

    /// Queues `edits` to be written after the save delay, with the changes
    /// queued with them: the last edit of each key is written. The write
    /// happens off this thread.
    pub fn save(&self, edits: Vec<SettingEdit>) {
        for e in &edits {
            self.pending.add(e.key);
        }
        if let Err(mpsc::SendError(Job::Change(edits))) = self.tx.send(Job::Change(edits)) {
            for e in &edits {
                self.pending.sub(e.key);
            }
        }
    }

    /// Queues `edits` as one write, after the changes already queued and
    /// without the save delay; the outcome comes from [`Self::try_read`] as a
    /// [`FileRead::Saved`]. False if the thread is gone, so nothing will
    /// answer.
    #[must_use]
    pub fn save_now(&self, edits: Vec<SettingEdit>) -> bool {
        self.tx.send(Job::Batch(edits)).is_ok()
    }

    /// The next read of the file the window has not taken, in the order the
    /// reads were made; `None` when there is none (or the thread has ended
    /// and everything was taken).
    pub fn try_read(&self) -> Option<FileRead> {
        self.reads.lock().ok()?.try_recv().ok()
    }

    /// Whether a change to the setting at `key` (a catalogue key) is queued
    /// or being written.
    #[must_use]
    pub fn is_pending(&self, key: &str) -> bool {
        self.pending.is_pending(key)
    }

    /// The write errors since the last call.
    pub fn take_errors(&self) -> Vec<ConfigError> {
        self.errors
            .lock()
            .map_or_else(|_| Vec::new(), |mut e| std::mem::take(&mut *e))
    }

    /// Whether the thread is still running. When it is not, no save is
    /// written and no read comes; reads it sent before it ended can still be
    /// taken.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Blocks until every job queued before this call is done: changes
    /// queued with [`Self::save`] are written without waiting out their
    /// delay, and the reads that were asked for are ready for
    /// [`Self::try_read`]. Returns at once if the thread has ended. For
    /// tests and for shutdown; never call it from a frame.
    pub fn settle(&self) {
        let (answer, answered) = mpsc::channel();
        if self.tx.send(Job::Barrier(answer)).is_ok() {
            // An error is the thread ending with the barrier unanswered.
            let _ = answered.recv();
        }
    }

    /// What the watcher calls on a change: asks the thread to read the
    /// file, after any Save already queued but ahead of changes still
    /// waiting out the delay (the window holds those back while it applies
    /// the read).
    fn reloader(&self) -> impl Fn() + Send + 'static {
        let tx = self.tx.clone();
        move || {
            // A thread that has stopped wants no reads.
            let _ = tx.send(Job::Reload);
        }
    }
}

impl Drop for SettingsFile {
    /// Flushes what is pending before the process exits (the one wait on
    /// the UI thread, at shutdown). Asks with `Job::Stop`, not by hanging
    /// up: the watcher's reloader holds a sender too.
    fn drop(&mut self) {
        // No more reloads are wanted.
        self.watcher = None;
        let _ = self.tx.send(Job::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The `witty-config-write` thread's state: the file, the base its next
/// load reads over, and where its reads and write errors go.
struct Worker {
    path: PathBuf,
    /// The last load's settings: a key that fails in the next keeps its
    /// value here.
    last: Settings,
    /// The built-in list follows the most recent scan across reloads.
    defaults: Settings,
    scan: Option<(Installed, PathBuf)>,
    using_builtins: bool,
    delay: Duration,
    reads: mpsc::Sender<FileRead>,
    wake: Wake,
    errors: Arc<Mutex<Vec<ConfigError>>>,
    pending: Arc<Pending>,
}

impl Worker {
    /// Runs the jobs in order until [`Job::Stop`] (or every sender is gone),
    /// writing what is queued before it ends.
    fn run(mut self, jobs: &mpsc::Receiver<Job>) {
        while let Ok(first) = jobs.recv() {
            let mut changes = Vec::new();
            let mut batch = None;
            let mut barriers = Vec::new();
            let mut stop = false;
            match first {
                Job::Change(edits) => changes.extend(edits),
                Job::Batch(edits) => batch = Some(edits),
                Job::Discover(installed, dir) => {
                    self.discover(installed, dir);
                    continue;
                }
                Job::Reload => {
                    self.reload();
                    continue;
                }
                Job::Barrier(answer) => {
                    let _ = answer.send(());
                    continue;
                }
                Job::Stop => return,
            }
            // A batch or a barrier ends the wait: the changes queued before
            // it are written first, and nothing waits for the delay. A
            // reload does not: it is read and sent at once, and the window
            // holds its values for the changes still queued.
            let mut deadline = Instant::now() + self.delay;
            while batch.is_none() && barriers.is_empty() {
                match jobs.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(Job::Change(edits)) => {
                        changes.extend(edits);
                        deadline = Instant::now() + self.delay;
                    }
                    Ok(Job::Batch(edits)) => batch = Some(edits),
                    Ok(Job::Reload) => self.reload(),
                    Ok(Job::Discover(installed, dir)) => self.discover(installed, dir),
                    Ok(Job::Barrier(answer)) => barriers.push(answer),
                    Err(RecvTimeoutError::Timeout) => break,
                    Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => {
                        stop = true;
                        break;
                    }
                }
            }
            self.write_changes(changes);
            if let Some(edits) = batch {
                self.write_batch(&edits);
            }
            for answer in barriers {
                let _ = answer.send(());
            }
            if stop {
                return;
            }
        }
    }

    /// Writes the choices, the last edit of each key, then marks them no
    /// longer pending.
    fn write_changes(&self, changes: Vec<SettingEdit>) {
        let queued: Vec<&'static str> = changes.iter().map(|e| e.key).collect();
        let (unlocked, errors) = write_each(&coalesce(changes), |edit| {
            update_settings(
                &self.path,
                LOCK_WAIT,
                || {},
                |text| {
                    edit_with_defaults(&self.path, text, std::slice::from_ref(edit), &self.defaults)
                },
            )
        });
        if let Some(reason) = unlocked {
            tracing::warn!(
                path = %self.path.display(),
                reason = %reason,
                "settings saved without the lock; a concurrent Witty save may be lost"
            );
        }
        if !errors.is_empty() {
            for e in &errors {
                tracing::warn!(error = %e, "settings not saved");
            }
            if let Ok(mut errs) = self.errors.lock() {
                errs.extend(errors);
            }
            (self.wake)();
        }
        // Only now is the file current: a reload before this would show an
        // older value than the window's.
        for key in queued {
            self.pending.sub(key);
        }
    }

    /// Writes a Save's edits and answers with the file read after it,
    /// whether or not the write succeeded.
    fn write_batch(&mut self, edits: &[SettingEdit]) {
        // A first Save can remove a built-in. If we can't reserve its record,
        // don't write a list that another window could immediately undo.
        let save = || {
            let offered = self.scan.as_ref().filter(|(installed, _)| {
                self.using_builtins
                    && edits.iter().any(|e| e.key == "profiles")
                    && installed.profiles().next().is_some()
            });
            let reservation = offered
                .map(|(installed, dir)| {
                    super::discovered::Reservation::acquire(dir)
                        .map(|held| (held, installed))
                        .map_err(|source| ConfigError::Io {
                            path: dir.clone(),
                            source,
                        })
                })
                .transpose()?;
            let saved = update_settings(
                &self.path,
                LOCK_WAIT,
                || {},
                |text| edit_with_defaults(&self.path, text, edits, &self.defaults),
            )?;
            if let Some((held, installed)) = reservation {
                held.remember(installed);
            }
            Ok(saved)
        };
        let outcome = match save() {
            Ok(saved) => {
                if let Saved::Unlocked(reason) = saved {
                    tracing::warn!(
                        path = %self.path.display(),
                        reason = %reason,
                        "settings saved without the lock; a concurrent Witty save may be lost"
                    );
                }
                let file = self.load();
                for e in &file.errors {
                    tracing::warn!(error = %e, "settings saved; the file read back has an error");
                }
                SaveOutcome::Written(file)
            }
            Err(error) => {
                tracing::warn!(error = %error, "settings not saved");
                SaveOutcome::Failed {
                    error,
                    file: self.load(),
                }
            }
        };
        self.send(FileRead::Saved(outcome));
    }

    fn discover(&mut self, installed: Installed, dir: PathBuf) {
        self.defaults.profiles = builtin_profiles(&installed);
        let added = super::discovered::discover(&self.path, &dir, &installed)
            .inspect_err(|e| tracing::warn!(error=%e,"could not update discovered profiles"))
            .unwrap_or_default();
        let file = self.load();
        self.scan = Some((installed, dir));
        self.send(FileRead::Discovered { file, added });
    }

    /// Reads the file for the watcher and sends it.
    fn reload(&mut self) {
        let loaded = self.load();
        self.send(FileRead::Reload(loaded));
    }

    /// Reads the file over the last read, which it then becomes.
    fn load(&mut self) -> Loaded {
        let loaded = load_with_defaults(&self.path, &self.last, &self.defaults);
        self.using_builtins = loaded.uses_builtin_profiles;
        self.last.clone_from(&loaded.settings);
        loaded
    }

    fn send(&self, read: FileRead) {
        // The window may have closed; nobody then wants the read.
        let _ = self.reads.send(read);
        (self.wake)();
    }
}

/// Writes each of `edits` with `write`, in order, whatever the one before
/// gave. Gives the reason the first write without the lock gave (a batch logs
/// one warning, however many of its writes went unlocked) and every write's
/// error, in order.
fn write_each(
    edits: &[SettingEdit],
    mut write: impl FnMut(&SettingEdit) -> Result<Saved, ConfigError>,
) -> (Option<io::Error>, Vec<ConfigError>) {
    let mut unlocked = None;
    let mut errors = Vec::new();
    for edit in edits {
        match write(edit) {
            Ok(Saved::Unlocked(reason)) => {
                unlocked.get_or_insert(reason);
            }
            Ok(Saved::Locked | Saved::Unchanged) => {}
            Err(e) => errors.push(e),
        }
    }
    (unlocked, errors)
}

/// Keeps the last edit of each key, in the order the keys first appeared.
fn coalesce(edits: Vec<SettingEdit>) -> Vec<SettingEdit> {
    let mut out: Vec<SettingEdit> = Vec::new();
    for e in edits {
        match out.iter_mut().find(|o| o.key == e.key) {
            Some(slot) => *slot = e,
            None => out.push(e),
        }
    }
    out
}

#[cfg(test)]
mod tests;
