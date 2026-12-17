//! The file-backed [`ShownStore`]: one record file per helper process in a folder.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::TrayError;
use crate::ports::ShownStore;

/// The longest record file read (and written); anything longer is not ours.
const MAX_FILE: usize = 16 * 1024;
/// The most names in the record folder looked at; more are not ours.
const MAX_FILES: usize = 256;
/// The suffix of a record file being written by an older build (the writer's own temp names end
/// in `.witty-tmp`); the leftovers of a crash under that build are still taken and deleted.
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
    /// `.<record name>.<pid>.<n>.witty-tmp`); a live helper's, and a fresh one, are left alone.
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
            witty_platform::remove_stale_temps(&self.dir.join(record), now);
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
        witty_platform::create_private_dir_all(&self.dir)?;
        // Private: only Witty reads the record. ReplaceLink: it is this process's own file, never a
        // link's target. No folder sync and no stamp: it is rewritten on every notification, and
        // every save of it goes through the record's lock.
        let options = witty_platform::ReplaceOptions {
            mode: witty_platform::FileMode::Private,
            symlink: witty_platform::OnSymlink::ReplaceLink,
            sync_dir: false,
            unless_changed: None,
        };
        witty_platform::replace_file(&path, text.as_bytes(), &options)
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
