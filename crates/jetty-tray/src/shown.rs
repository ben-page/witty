//! The record of the notifications on screen, so the next helper closes what this one left (issue #357).
//!
//! A helper that ends abnormally (a crash, a lost bus connection) leaves its notifications on screen, and the helper
//! the server starts next does not know their ids: a click on one does nothing and nothing withdraws it. So every
//! notification shown is recorded, with the server that gave its id, and forgotten when it is closed; the next
//! helper's first call (at its start) closes whatever the record still names, each at its own server, and clears it.
//!
//! [`RecordingNotifier`] wraps the real [`Notifier`] and keeps the [`ShownRecord`]; [`FileShown`] keeps the record in
//! the folder the binary names, one file per helper process: two helpers overlap at a server handover (the old one
//! still closing while the new one shows), and each writes only its own file, so neither erases the other's entries
//! (issue #359).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::TrayError;
use crate::model::{Notification, Shown};
use crate::ports::{Notifier, ShownStore};

/// The most notifications recorded; the oldest are dropped first.
const MAX_ENTRIES: usize = 128;
/// The longest record file read (and written); anything longer is not ours.
const MAX_FILE: usize = 16 * 1024;
/// The most names in the record folder looked at; more are not ours.
const MAX_FILES: usize = 256;
/// The suffix of a record file being written by an older build (the writer's own temp names end
/// in `.jetty-tmp`); the leftovers of a crash under that build are still taken and deleted.
const TMP: &str = ".tmp";

/// One process for the life of the machine: its pid and when it started (in clock ticks since boot).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProcessKey {
    /// The process id.
    pub pid: u32,
    /// When the process started; a reused pid has a later start.
    pub started: u64,
}

impl ProcessKey {
    /// The record file name of this process: `<pid>-<started>`.
    fn file_name(self) -> String {
        format!("{}-{}", self.pid, self.started)
    }

    /// The process a record file name names, and whether the file is one being written (`<pid>-<started>.tmp`).
    fn of_file(name: &str) -> Option<(Self, bool)> {
        let (key, tmp) = match name.strip_suffix(TMP) {
            Some(key) => (key, true),
            None => (name, false),
        };
        let (pid, started) = key.split_once('-')?;
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(pid) || !digits(started) {
            return None;
        }
        let key = Self {
            pid: pid.parse().ok()?,
            started: started.parse().ok()?,
        };
        Some((key, tmp))
    }
}

/// The record kept in a folder, one file per helper process: the [`ShownStore`] the binary supplies. Each file is
/// one `<server> <id>` per line, oldest first, named by its process ([`ProcessKey`]).
pub struct FileShown {
    dir: PathBuf,
    /// This process: it writes only its own file.
    me: ProcessKey,
    /// Whether a process is still running; the records of the others are taken over.
    alive: Box<dyn Fn(ProcessKey) -> bool + Send>,
}

impl std::fmt::Debug for FileShown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileShown")
            .field("dir", &self.dir)
            .field("me", &self.me)
            .finish_non_exhaustive()
    }
}

impl FileShown {
    /// The store of process `me` in the folder `dir`; `alive` tells whether a process still runs.
    pub fn new(
        dir: impl Into<PathBuf>,
        me: ProcessKey,
        alive: impl Fn(ProcessKey) -> bool + Send + 'static,
    ) -> Self {
        Self {
            dir: dir.into(),
            me,
            alive: Box::new(alive),
        }
    }

    fn own_file(&self) -> PathBuf {
        self.dir.join(self.me.file_name())
    }

    /// Removes the stale temp files of crashed saves of dead helpers' records (the writer's
    /// `.<record name>.<pid>.<n>.jetty-tmp`); a live helper's, and a fresh one, are left alone.
    fn sweep_dead_temps(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let now = std::time::SystemTime::now();
        let records: std::collections::BTreeSet<String> = entries
            .take(MAX_FILES)
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let record = name.strip_prefix('.')?.split('.').next()?.to_owned();
                let (key, tmp) = ProcessKey::of_file(&record)?;
                (!tmp && key != self.me && !(self.alive)(key)).then_some(record)
            })
            .collect();
        for record in records {
            jetty_platform::remove_stale_temps(&self.dir.join(record), now);
        }
    }

    /// The files of helpers that are gone, the oldest helper's first (a file being written last among its own):
    /// each its path and whether it is a record (not one being written). Names that are not a helper's file, and
    /// anything but a plain file, are left alone.
    fn dead_files(&self) -> Vec<(PathBuf, bool)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut dead: Vec<(ProcessKey, bool, PathBuf)> = entries
            .take(MAX_FILES)
            .filter_map(Result::ok)
            .filter_map(|e| {
                let (key, tmp) = ProcessKey::of_file(e.file_name().to_str()?)?;
                let plain = e.file_type().is_ok_and(|t| t.is_file());
                (plain && key != self.me && !(self.alive)(key)).then(|| (key, tmp, e.path()))
            })
            .collect();
        dead.sort_by_key(|(key, tmp, _)| (key.started, key.pid, *tmp));
        dead.into_iter().map(|(_, tmp, p)| (p, !tmp)).collect()
    }
}

/// The entries of the record file at `path`; none when it is unreadable or too long. Lines that are not
/// `<server> <id>` (a server without whitespace, an id that fits `u32`) are skipped.
fn read_record(path: &Path) -> Vec<(u32, String)> {
    let text = match std::fs::metadata(path) {
        Ok(m) if m.len() <= MAX_FILE as u64 => std::fs::read_to_string(path).unwrap_or_default(),
        Ok(_) => {
            tracing::warn!(path = %path.display(), "a tray notification record is too long; ignoring it");
            String::new()
        }
        Err(_) => String::new(),
    };
    text.lines().filter_map(parse_line).collect()
}

impl ShownStore for FileShown {
    /// The entries recorded by helpers that are gone, the oldest helper's (by start) first, taken over: saved as this process's own
    /// record, then their files deleted, so a crash at any point leaves them to the helper after. A dead helper's
    /// files are kept when its entries could not be saved. Two helpers starting together may both take a record
    /// over; each then closes it, which is harmless.
    fn load(&self) -> Vec<(u32, String)> {
        let dead = self.dead_files();
        let taken: Vec<_> = dead
            .iter()
            .filter(|(_, record)| *record)
            .flat_map(|(path, _)| read_record(path))
            .collect();
        if !taken.is_empty()
            && let Err(e) = self.save(&taken)
        {
            tracing::warn!(error = %e, "a dead tray helper's notification record could not be taken over");
            return taken;
        }
        for (path, _) in &dead {
            if let Err(e) = std::fs::remove_file(path) {
                tracing::debug!(error = %e, path = %path.display(), "a dead tray helper's record was not deleted");
            }
        }
        self.sweep_dead_temps();
        taken
    }

    /// Records `shown` in this process's file, creating the folder (private): written to a temporary file beside
    /// it, then renamed over it, so a crash never leaves half a file. An empty record deletes the file. An entry
    /// whose server the format cannot hold (empty, or with whitespace) is left out, and the oldest entries are
    /// left out as needed to keep the file short enough to be read back.
    ///
    /// # Errors
    /// [`TrayError::Io`] when the folder, the temporary file, the rename or the delete fails.
    fn save(&self, shown: &[(u32, String)]) -> Result<(), TrayError> {
        let path = self.own_file();
        let mut lines: VecDeque<String> = shown
            .iter()
            .filter(|(_, server)| representable(server))
            .map(|(id, server)| format!("{server} {id}\n"))
            .collect();
        let mut len: usize = lines.iter().map(String::len).sum();
        while len > MAX_FILE {
            len -= lines.pop_front().map_or(0, |l| l.len());
        }
        if lines.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        let text: String = lines.into_iter().collect();
        jetty_platform::create_private_dir_all(&self.dir)?;
        // Private: only Jetty reads the record. ReplaceLink: it is this process's own file, never a
        // link's target. No folder sync and no stamp: it is rewritten on every notification, and
        // every save of it goes through the record's lock.
        let options = jetty_platform::ReplaceOptions {
            mode: jetty_platform::FileMode::Private,
            symlink: jetty_platform::OnSymlink::ReplaceLink,
            sync_dir: false,
            unless_changed: None,
        };
        jetty_platform::replace_file(&path, text.as_bytes(), &options)
            .map_err(|e| TrayError::Io(std::io::Error::from(e)))?;
        Ok(())
    }
}

/// Whether the record file can hold `server`: it is the line's first word.
fn representable(server: &str) -> bool {
    !server.is_empty() && !server.contains(char::is_whitespace)
}

/// The entry a record line names, if it is `<server> <id>`.
fn parse_line(line: &str) -> Option<(u32, String)> {
    let (server, id) = line.split_once(' ')?;
    if !representable(server) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((id.parse().ok()?, server.to_owned()))
}

/// The record of the notifications on screen, shared by every [`RecordingNotifier`] on it (its clones are the same
/// record): a retired client's worker may still be closing while the new client's shows.
#[derive(Clone)]
pub struct ShownRecord {
    state: Arc<Mutex<RecordState>>,
}

/// What the record's lock guards.
struct RecordState {
    store: Box<dyn ShownStore>,
    /// The notifications on screen, oldest first: each its id and the server that gave it.
    shown: VecDeque<(u32, String)>,
    /// Whether the entries read at the start have been taken to close.
    cleaned: bool,
}

impl std::fmt::Debug for ShownRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock();
        f.debug_struct("ShownRecord")
            .field("shown", &state.shown)
            .field("cleaned", &state.cleaned)
            .finish_non_exhaustive()
    }
}

impl ShownRecord {
    /// The record kept by `store`, starting from what it holds (the newest 128): those are what a
    /// previous helper left on screen, closed by the first notification call through any notifier on the record.
    pub fn new(store: Box<dyn ShownStore>) -> Self {
        let mut shown: VecDeque<_> = store.load().into();
        while shown.len() > MAX_ENTRIES {
            shown.pop_front();
        }
        Self {
            state: Arc::new(Mutex::new(RecordState {
                store,
                shown,
                cleaned: false,
            })),
        }
    }

    /// Forgets the notification `id` that `server` gave (it closed); nothing if the record does not name it.
    pub fn forget(&self, id: u32, server: &str) {
        let mut state = self.lock();
        let before = state.shown.len();
        state.shown.retain(|(i, s)| !(*i == id && s == server));
        if state.shown.len() != before {
            state.save();
        }
    }

    /// Records the notification `id` that `server` gave, dropping the oldest beyond [`MAX_ENTRIES`].
    fn remember(&self, id: u32, server: &str) {
        let mut state = self.lock();
        state.shown.retain(|(i, s)| !(*i == id && s == server));
        state.shown.push_back((id, server.to_owned()));
        while state.shown.len() > MAX_ENTRIES {
            state.shown.pop_front();
        }
        state.save();
    }

    /// The entries the previous helper left, taken out of the record, the first time it is asked; empty after.
    fn take_left_over(&self) -> Vec<(u32, String)> {
        let mut state = self.lock();
        if state.cleaned {
            return Vec::new();
        }
        state.cleaned = true;
        let left: Vec<_> = state.shown.drain(..).collect();
        if !left.is_empty() {
            state.save();
        }
        left
    }

    fn lock(&self) -> MutexGuard<'_, RecordState> {
        // A panic while the lock was held leaves the entries a valid list (each change is one step, the save
        // reads them only), so the record carries on rather than taking the notifier down with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl RecordState {
    /// Saves the entries; a failure is logged (the record is a best effort, never a reason to fail a call).
    fn save(&self) {
        let shown: Vec<_> = self.shown.iter().cloned().collect();
        if let Err(e) = self.store.save(&shown) {
            tracing::warn!(error = %e, "the tray's notification record could not be saved");
        }
    }
}

/// A `Notifier` that keeps a [`ShownRecord`] of what `inner` shows: a show is recorded, a close forgets it. Its
/// first call (the first through any notifier on the record; the worker's first is `body_markup`, at every client
/// start) first closes what the record held at the start, each at its own server.
///
/// The record's lock is never held across a call to `inner`, which may block for seconds.
#[derive(Debug)]
pub struct RecordingNotifier<N: Notifier> {
    inner: N,
    record: ShownRecord,
}

impl<N: Notifier> RecordingNotifier<N> {
    /// A notifier that shows and closes through `inner` and keeps `record`.
    pub fn new(inner: N, record: ShownRecord) -> Self {
        Self { inner, record }
    }

    /// Closes what the previous helper left on screen, once per record; a failure is logged (the server may have
    /// gone, or the user closed it).
    fn close_left_over(&self) {
        for (id, server) in self.record.take_left_over() {
            if let Err(e) = self.inner.close(id, &server) {
                tracing::debug!(error = %e, id, server, "a notification left on screen could not be closed");
            }
        }
    }
}

impl<N: Notifier> Notifier for RecordingNotifier<N> {
    fn body_markup(&self) -> Result<bool, TrayError> {
        self.close_left_over();
        self.inner.body_markup()
    }

    fn notify(&self, n: &Notification) -> Result<Shown, TrayError> {
        self.close_left_over();
        let shown = self.inner.notify(n)?;
        self.record.remember(shown.id, &shown.server);
        Ok(shown)
    }

    /// Closes the notification and forgets it whether or not the call succeeds; forgotten after the call, so a
    /// helper that dies during it leaves the next one the id.
    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        self.close_left_over();
        let result = self.inner.close(id, server);
        self.record.forget(id, server);
        result
    }
}

/// A notifier that is recorded when the helper has a [`ShownRecord`] and is `inner` as it is when it has none.
#[derive(Debug)]
pub enum MaybeRecording<N: Notifier> {
    /// Shows are recorded.
    Recording(RecordingNotifier<N>),
    /// No record: calls go straight to the notifier.
    Plain(N),
}

impl<N: Notifier> MaybeRecording<N> {
    /// `inner`, recording into `record` when there is one.
    pub fn new(inner: N, record: Option<&ShownRecord>) -> Self {
        match record {
            Some(r) => Self::Recording(RecordingNotifier::new(inner, r.clone())),
            None => Self::Plain(inner),
        }
    }
}

impl<N: Notifier> Notifier for MaybeRecording<N> {
    fn body_markup(&self) -> Result<bool, TrayError> {
        match self {
            Self::Recording(n) => n.body_markup(),
            Self::Plain(n) => n.body_markup(),
        }
    }

    fn notify(&self, n: &Notification) -> Result<Shown, TrayError> {
        match self {
            Self::Recording(r) => r.notify(n),
            Self::Plain(p) => p.notify(n),
        }
    }

    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        match self {
            Self::Recording(n) => n.close(id, server),
            Self::Plain(n) => n.close(id, server),
        }
    }
}

#[cfg(test)]
mod tests;
