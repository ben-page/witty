//! Writing setting edits back to the config file, batched, atomically and
//! comment-preserving: the lock, the read, the pure [`edit_text`] and the
//! platform's [`replace_file`].

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use witty_platform::{
    FileLock, FileMode, FileStamp, LockError, OnSymlink, ReplaceError, ReplaceOptions, lock_file,
    replace_file,
};

use crate::ConfigError;
use crate::schema::{SettingEdit, edit_text};

/// What a write of settings did.
#[must_use = "a write without the lock is to be logged"]
#[derive(Debug)]
pub enum Saved {
    /// The edits change nothing: nothing was written. Found by the first,
    /// unlocked read, nothing was locked or created either; found by the read
    /// under the lock (another program made the same edits meanwhile), the
    /// folder and the lock file may have been created.
    Unchanged,
    /// Written while holding the config file's lock.
    Locked,
    /// Written without the lock, which could not be taken for a reason other
    /// than another writer (a file system without locks, or a lock file that
    /// cannot be resolved or opened): only the stamp check guarded the write
    /// against another Witty writer. It carries that reason, for the caller to
    /// log.
    Unlocked(io::Error),
}

/// Applies every edit in one read, one check and one atomic write, keeping
/// everything else byte for byte, and says whether the lock was held.
///
/// A missing file is an empty document. Edits that change nothing in the
/// first read give [`Saved::Unchanged`] before anything is locked or created
/// (if only the read under the lock finds them made, it is still `Unchanged`,
/// after the folder and the lock file). Otherwise the folder is created if
/// missing, and the file is replaced through [`replace_file`]: a temp file
/// beside the file it replaces, synced, renamed over it, then the folder
/// synced. The file's permission bits are kept (0600
/// for a new file); a symlinked config file stays a link and its target
/// changes, but a hard-linked file is replaced by a new inode (the hard link
/// stops being shared). The edit itself is [`edit_text`]; if it is refused,
/// nothing is written.
///
/// Two writers keep both edits. Every Witty writer (each window's process and
/// the tray) holds the config file's lock from the locked read to the
/// rename: a hidden `.<name>.witty-lock` beside the file that is replaced (a
/// symlink's target), created when missing and never deleted. The wait for it is
/// bounded by 2 s. Where the lock cannot be taken for a reason other than
/// another writer (a file system without locks), the write goes on unlocked
/// and gives [`Saved::Unlocked`] with that reason, for the caller to log. A program that does
/// not take the lock (an editor) can still save after the read: the stamp of
/// the file read (a symlink's target) is compared again after the temp file
/// is written, just before the rename, and if it changed the file is read
/// again and the edits are applied to the new text (a deleted file is an
/// empty document again), up to three times; then the write fails and
/// nothing is written. Only a save between that comparison and the rename is
/// lost.
///
/// It blocks the calling thread for the lock wait and the file work.
///
/// # Errors
/// As [`edit_text`], and [`ConfigError::Io`] if reading, creating the folder
/// or writing fails, another writer holds the lock past the bound, or the
/// file changes on every attempt.
pub fn write_settings(path: &Path, edits: &[SettingEdit]) -> Result<Saved, ConfigError> {
    write_settings_with(path, edits, LOCK_WAIT, || {})
}

/// The longest a writer waits for another writer's lock. A writer holds it
/// for a read, two parses and a temp write with `fsync`: milliseconds, or a
/// few hundred on a slow disk. Writers are people saving settings (a window's
/// Save, a menu choice, the tray), so more than two queue rarely; 2 s covers
/// several slow ones, and is short enough that a writer that hangs while
/// holding the lock costs a Save a short, visible wait, not a stuck thread.
pub(super) const LOCK_WAIT: Duration = Duration::from_secs(2);

/// How many times the edits are applied to a fresh text before the write
/// gives up. Each retry means another program saved inside the few
/// milliseconds between a read and the rename; three in a row means something
/// rewrites the file continuously, and a visible error beats spinning.
const ATTEMPTS: usize = 3;

/// [`write_settings`], with the lock's bound and a step (`between`) run after
/// each read under the lock, just before the replace: the tests' seam. A save
/// there lands between the read and the stamp check, as one during the temp
/// write does. Production passes [`LOCK_WAIT`] and a no-op.
fn write_settings_with(
    path: &Path,
    edits: &[SettingEdit],
    lock_wait: Duration,
    between: impl FnMut(),
) -> Result<Saved, ConfigError> {
    update_settings(path, lock_wait, between, |text| {
        edit_text(path, text, edits)
    })
}

/// Recompute the edit on the locked read and each retry. Discovery must
/// never apply a list built from a stale snapshot of the user's profiles.
pub(super) fn update_settings(
    path: &Path,
    lock_wait: Duration,
    mut between: impl FnMut(),
    mut edit: impl FnMut(&str) -> Result<String, ConfigError>,
) -> Result<Saved, ConfigError> {
    let io_err = |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    };
    // Edits that change nothing take no lock and create no folder.
    let (text, _) = read(path).map_err(io_err)?;
    if edit(&text)? == text {
        return Ok(Saved::Unchanged);
    }
    fs::create_dir_all(dir_of(path)).map_err(io_err)?;
    // The lock, released when dropped, on every return; or why the write goes
    // on without it.
    let lock = lock(path, lock_wait).map_err(io_err)?;
    for _ in 0..ATTEMPTS {
        // Read again under the lock: another writer may have saved since.
        let (text, stamp) = read(path).map_err(io_err)?;
        let out = edit(&text)?;
        if out == text {
            return Ok(Saved::Unchanged);
        }
        between();
        // A file a person edits: its bits kept, a symlink written through,
        // the folder synced (they were told it is saved), and nothing renamed
        // over a file another program changed since `stamp`.
        let options = ReplaceOptions {
            mode: FileMode::KeepExisting,
            symlink: OnSymlink::WriteThrough,
            sync_dir: true,
            unless_changed: Some(stamp),
        };
        match replace_file(path, out.as_bytes(), &options) {
            Ok(()) => {
                return Ok(match lock {
                    Ok(_held) => Saved::Locked,
                    Err(reason) => Saved::Unlocked(reason),
                });
            }
            Err(ReplaceError::Changed) => {}
            Err(ReplaceError::Io(e)) => return Err(io_err(e)),
        }
    }
    Err(io_err(io::Error::new(
        io::ErrorKind::ResourceBusy,
        "the config file changed during every attempt to save settings; nothing was saved",
    )))
}

/// The config file's text and the stamp of the file it was read from,
/// through the open handle (a symlink's target, the file [`replace_file`]
/// compares), taken before the bytes are read. A missing file is empty, with
/// [`FileStamp::absent`].
fn read(path: &Path) -> io::Result<(String, FileStamp)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok((String::new(), FileStamp::absent()));
        }
        Err(e) => return Err(e),
    };
    let stamp = FileStamp::of(&file.metadata()?);
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok((text, stamp))
}

/// Takes the lock of the config file at `path`, waiting up to `wait` for
/// another writer to let go; the lock is held until the returned
/// [`FileLock`] is dropped.
///
/// Only contention waits. When the lock cannot be taken for any other reason
/// (the lock file cannot be resolved, created or opened, or locking fails:
/// `ENOLCK` on a mount without lock support, anything else), it gives that
/// reason as the inner `Err` and the write goes on unlocked, guarded only by
/// the stamp check before the rename, as a file system without locks allows.
///
/// # Errors
/// `TimedOut` if another writer still holds the lock after `wait`.
fn lock(path: &Path, wait: Duration) -> io::Result<Result<FileLock, io::Error>> {
    let lock = match lock_path(path) {
        Ok(lock) => lock,
        Err(reason) => return Ok(Err(reason)),
    };
    match lock_file(&lock, wait) {
        Ok(held) => Ok(Ok(held)),
        Err(LockError::Unavailable(reason)) => Ok(Err(reason)),
        Err(LockError::Busy) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "another Witty window or the tray is still saving settings after {} s; \
                 nothing was saved",
                wait.as_secs_f32()
            ),
        )),
    }
}

/// The lock file of the config file at `path`: `.<name>.witty-lock` beside
/// the file that is replaced (a symlink's target), a name the watcher's
/// file-name filter cannot mistake for the config file.
pub(crate) fn lock_path(path: &Path) -> io::Result<PathBuf> {
    let target = target_of(path)?;
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let mut lock = OsString::from(".");
    lock.push(name);
    lock.push(".witty-lock");
    Ok(dir_of(&target).join(lock))
}

/// The file a write to `path` replaces: a symlink's target, else `path`.
fn target_of(path: &Path) -> io::Result<PathBuf> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        fs::canonicalize(path)
    } else {
        Ok(path.to_owned())
    }
}

/// The directory holding `file` (`.` for a bare name).
fn dir_of(file: &Path) -> PathBuf {
    match file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_owned(),
        _ => PathBuf::from("."),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;
    use crate::schema::test_support::{edit, font_size, loaded, scroll};
    use crate::schema::{COMMENTED, SettingValue};

    fn file(dir: &tempfile::TempDir, text: &str) -> PathBuf {
        let p = dir.path().join("config.toml");
        fs::write(&p, text).unwrap();
        p
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Asserts that a write's [`Saved`] matches `pattern` (and the guard),
    /// showing it if not: an [`io::Error`] has no `PartialEq`.
    macro_rules! assert_saved {
        ($saved:expr, $pattern:pat $(if $guard:expr)? $(,)?) => {{
            let saved = $saved;
            assert!(matches!(saved, $pattern $(if $guard)?), "{saved:?}");
        }};
    }

    /// What a write leaves beside `config.toml`: the file and its lock.
    const LEFT: [&str; 2] = [".config.toml.witty-lock", "config.toml"];

    #[test]
    fn the_write_settings_doc_states_the_constants() {
        // The doc is the `///` lines above `write_settings`, joined with
        // spaces so a phrase wrapped across lines still matches.
        let src = include_str!("write.rs");
        let end = src.find("pub fn write_settings(").unwrap();
        let doc = src[..end]
            .lines()
            .rev()
            .skip(1)
            .take_while(|l| l.starts_with("///"))
            .map(|l| l.trim_start_matches("///").trim())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" ");
        let words = ["zero", "one", "two", "three", "four", "five"];
        for needle in [
            format!("bounded by {} s", LOCK_WAIT.as_secs()),
            format!("up to {} times", words[ATTEMPTS]),
        ] {
            assert!(doc.contains(&needle), "the doc lacks {needle:?}: {doc}");
        }
    }

    #[test]
    fn write_creates_missing_file_and_table() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("config.toml");
        assert_saved!(write_settings(&p, &[scroll()]).unwrap(), Saved::Locked);
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "[tabs]\nstyle = \"scroll\"\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn write_keeps_permission_bits_of_an_existing_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            let p = file(&dir, "");
            fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
            assert_saved!(write_settings(&p, &[scroll()]).unwrap(), Saved::Locked);
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_follows_symlink_and_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let target = real.join("witty.toml");
        fs::write(&target, "[tabs]\nstyle = \"wrap\"\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_saved!(write_settings(&link, &[scroll()]).unwrap(), Saved::Locked);
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "[tabs]\nstyle = \"scroll\"\n"
        );
        // No temp file is left behind, and the lock sits beside the target.
        assert_eq!(names(&real), [".witty.toml.witty-lock", "witty.toml"]);
        assert_eq!(names(dir.path()), ["config.toml", "real"]);
    }

    #[test]
    fn write_refuses_a_file_that_does_not_parse() {
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, "[font\nsize_px = \n");
        let err = write_settings(&p, &[scroll()]).unwrap_err();
        assert!(matches!(err, ConfigError::Parse { .. }), "{err:?}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "[font\nsize_px = \n");
    }

    #[test]
    fn write_refuses_a_result_the_loader_rejects() {
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, "");
        let err = write_settings(&p, &[font_size(500.0)]).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }), "{err:?}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "");
        // Refused before the lock is taken: nothing is left beside the file.
        assert_eq!(names(dir.path()), ["config.toml"]);
    }

    /// `edits` written to `p`, with `between` run after each read.
    fn write_between(
        p: &Path,
        edits: &[SettingEdit],
        between: impl FnMut(),
    ) -> Result<Saved, ConfigError> {
        write_settings_with(p, edits, LOCK_WAIT, between)
    }

    /// `step`, run on the first call only.
    fn once(mut step: impl FnMut()) -> impl FnMut() {
        let mut done = false;
        move || {
            if !done {
                done = true;
                step();
            }
        }
    }

    #[test]
    fn a_save_landing_mid_write_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let size = || [edit("font.size_px", Some(SettingValue::Float(16.0)))];
        let read = |p: &Path| fs::read_to_string(p).unwrap();

        // Another program saves another key between the read and the replace.
        let p = file(&dir, COMMENTED);
        let theirs =
            "# mine\nscrollback_lines = 700 # lines\n\n[font]\nfamily = \"Fira Code\" # good\n";
        assert_saved!(
            write_between(&p, &size(), once(|| fs::write(&p, theirs).unwrap())).unwrap(),
            Saved::Locked
        );
        assert_eq!(read(&p), format!("{theirs}size_px = 16.0\n"));
        assert_eq!(names(dir.path()), LEFT);

        // It saves the same key: the Witty edit wins, its other keys stay.
        let p = file(&dir, COMMENTED);
        let theirs = "[font]\nsize_px = 12.0 # theirs\n\n[tabs]\nstyle = \"wrap\"\n";
        assert_saved!(
            write_between(&p, &size(), once(|| fs::write(&p, theirs).unwrap())).unwrap(),
            Saved::Locked
        );
        assert_eq!(
            read(&p),
            "[font]\nsize_px = 16.0 # theirs\n\n[tabs]\nstyle = \"wrap\"\n"
        );

        // It leaves a file that is not TOML: refused, and the file is theirs.
        let p = file(&dir, COMMENTED);
        let err =
            write_between(&p, &size(), once(|| fs::write(&p, "[font\n").unwrap())).unwrap_err();
        assert!(matches!(err, ConfigError::Parse { .. }), "{err:?}");
        assert_eq!(read(&p), "[font\n");
        assert_eq!(names(dir.path()), LEFT);

        // It deletes the file: the edits apply to the empty document.
        let p = file(&dir, COMMENTED);
        assert_saved!(
            write_between(&p, &size(), once(|| fs::remove_file(&p).unwrap())).unwrap(),
            Saved::Locked
        );
        assert_eq!(read(&p), "[font]\nsize_px = 16.0\n");

        // It changes the file on every attempt: an error, and nothing written.
        let p = file(&dir, COMMENTED);
        let mut n = 0;
        let err = write_between(&p, &size(), || {
            n += 1;
            fs::write(&p, format!("scrollback_lines = {n}\n")).unwrap();
        })
        .unwrap_err();
        assert!(
            matches!(&err, ConfigError::Io { path, source }
                if path == &p && source.kind() == io::ErrorKind::ResourceBusy),
            "{err:?}"
        );
        assert_eq!(n, ATTEMPTS);
        assert_eq!(read(&p), format!("scrollback_lines = {ATTEMPTS}\n"));
        assert_eq!(names(dir.path()), LEFT);
    }

    #[test]
    fn a_same_length_save_after_the_read_is_kept() {
        // Another program saves after the writer's read under the lock, just before
        // `replace_file`. The save keeps the old text's length, so the file's size alone cannot
        // tell it apart. The stamp is compared after the temp write, so a save anywhere from the
        // read to the comparison is the same change to it; a save landing during the temp write
        // itself is witty-platform's `a_target_changed_since_the_stamp_is_refused`.
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, COMMENTED);
        let theirs = COMMENTED.replace("5000", "7000");
        assert_eq!(theirs.len(), COMMENTED.len());
        let size = [edit("font.size_px", Some(SettingValue::Float(16.0)))];
        let saved = write_between(
            &p,
            &size,
            once(|| {
                // Past the file system's timestamp tick, as a person's save is.
                std::thread::sleep(Duration::from_millis(20));
                fs::write(&p, &theirs).unwrap();
            }),
        )
        .unwrap();
        assert_saved!(saved, Saved::Locked);
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            format!("{theirs}size_px = 16.0\n")
        );
        assert_eq!(names(dir.path()), LEFT);
    }

    #[test]
    fn two_writers_keep_both_edits() {
        const ROUNDS: u32 = 10;
        type Value = fn(u32) -> SettingValue;
        let keys: [(&'static str, Value); 4] = [
            ("scrollback_lines", |i| {
                SettingValue::Int(1000 + i64::from(i))
            }),
            ("font.size_px", |i| SettingValue::Float(10.0 + f64::from(i))),
            ("activity_panel.width_px", |i| {
                SettingValue::Float(200.0 + f64::from(i))
            }),
            ("window.opacity", |i| {
                SettingValue::Float(f64::from(50 + i) / 100.0)
            }),
        ];
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, COMMENTED);
        // Each thread stands for one Witty process writing its own key. The
        // lock is not fair (a writer that lets go often takes it straight
        // back), so the last thread may wait out every other write, each with
        // an `fsync`. This test's claim is that no edit is lost; a bound well
        // above `LOCK_WAIT` keeps a slow disk from turning it into a timeout.
        // The bound itself is `a_held_lock_ends_in_an_error`'s.
        std::thread::scope(|s| {
            for (key, value) in keys {
                let p = &p;
                s.spawn(move || {
                    for i in 1..=ROUNDS {
                        let edits = [edit(key, Some(value(i)))];
                        assert_saved!(
                            write_settings_with(p, &edits, Duration::from_secs(30), || {}).unwrap(),
                            Saved::Locked
                        );
                    }
                });
            }
        });
        let text = fs::read_to_string(&p).unwrap();
        let s = loaded(&text);
        assert_eq!(s.scrollback_lines, 1010, "{text}");
        assert!((s.font.size_px - 20.0).abs() < 1e-4, "{text}");
        assert!((s.activity_panel.width_px - 210.0).abs() < 1e-4, "{text}");
        assert!((s.window.opacity - 0.6).abs() < 1e-4, "{text}");
        assert!(text.starts_with("# mine\n"), "{text}");
        assert_eq!(names(dir.path()), LEFT);
    }

    #[test]
    fn a_held_lock_ends_in_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, COMMENTED);
        let lock = lock_path(&p).unwrap();
        assert_eq!(lock, dir.path().join(".config.toml.witty-lock"));
        let held = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock)
            .unwrap();
        held.lock().unwrap();

        // A short bound keeps the test short; the production one is LOCK_WAIT.
        let wait = Duration::from_millis(200);
        let start = Instant::now();
        let err = write_settings_with(&p, &[scroll()], wait, || {}).unwrap_err();
        assert!(start.elapsed() >= wait);
        assert!(
            matches!(&err, ConfigError::Io { path, source }
                if path == &p && source.kind() == io::ErrorKind::TimedOut),
            "{err:?}"
        );
        assert!(err.to_string().contains("saving settings"), "{err}");
        assert_eq!(fs::read_to_string(&p).unwrap(), COMMENTED);

        // The holder lets go inside the bound: the write waits, then lands.
        let start = Instant::now();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(held);
        });
        assert_saved!(write_settings(&p, &[scroll()]).unwrap(), Saved::Locked);
        assert!(start.elapsed() >= Duration::from_millis(100));
        holder.join().unwrap();
        assert!(
            fs::read_to_string(&p)
                .unwrap()
                .contains("style = \"scroll\"")
        );
        // The lock file is left in place.
        assert_eq!(names(dir.path()), LEFT);
    }

    #[test]
    fn a_lock_that_cannot_be_taken_still_saves() {
        // A directory where the lock file goes: the lock cannot be opened, as
        // on a file system without locks. The write goes on unlocked,
        // guarded by the stamp check, and says so.
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, COMMENTED);
        fs::create_dir(lock_path(&p).unwrap()).unwrap();
        assert_saved!(
            write_settings(&p, &[scroll()]).unwrap(),
            Saved::Unlocked(ref e) if e.kind() == io::ErrorKind::IsADirectory
        );
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            format!("{COMMENTED}\n[tabs]\nstyle = \"scroll\"\n")
        );
        // The stamp check still keeps another program's save.
        let theirs = "scrollback_lines = 700\n";
        let size = [edit("font.size_px", Some(SettingValue::Float(16.0)))];
        assert_saved!(
            write_between(&p, &size, once(|| fs::write(&p, theirs).unwrap())).unwrap(),
            Saved::Unlocked(ref e) if e.kind() == io::ErrorKind::IsADirectory
        );
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            format!("{theirs}\n[font]\nsize_px = 16.0\n")
        );
        assert!(lock_path(&p).unwrap().is_dir());
        assert_eq!(names(dir.path()), LEFT);
    }

    #[test]
    fn write_saves_beside_an_error_elsewhere_and_keeps_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let text = "[keys]\nnew_tab = \"ctrl+\" # bad\n";
        let p = file(&dir, text);
        assert_saved!(write_settings(&p, &[scroll()]).unwrap(), Saved::Locked);
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            format!("{text}\n[tabs]\nstyle = \"scroll\"\n")
        );
    }

    #[test]
    fn a_failing_batch_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, COMMENTED);
        let err = write_settings(
            &p,
            &[
                edit("font.size_px", Some(SettingValue::Float(16.0))),
                edit("default_profile", Some(SettingValue::Str("nope".into()))),
            ],
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }), "{err:?}");
        assert_eq!(fs::read_to_string(&p).unwrap(), COMMENTED);
        // Refused before the lock is taken: nothing is left beside the file.
        assert_eq!(names(dir.path()), ["config.toml"]);
    }

    #[test]
    fn removing_a_missing_key_does_not_rewrite_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = file(&dir, COMMENTED);
        #[cfg(unix)]
        let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&p).unwrap());
        let saved = write_settings(
            &p,
            &[edit("font.size_px", None), edit("nothing.here", None)],
        )
        .unwrap();
        assert_saved!(saved, Saved::Unchanged);
        assert_saved!(
            write_settings(&p, &[edit("emoji_font", None)]).unwrap(),
            Saved::Unchanged
        );
        assert_eq!(fs::read_to_string(&p).unwrap(), COMMENTED);
        // A rewrite renames a temp file over the config file: a new inode.
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::MetadataExt::ino(&fs::metadata(&p).unwrap()),
            inode,
            "the file was rewritten"
        );
        // Nothing to write takes no lock: no lock file is created.
        assert_eq!(names(dir.path()), ["config.toml"]);
    }

    #[test]
    fn a_write_that_changes_nothing_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("witty");
        let p = folder.join("config.toml");
        let saved = write_settings(&p, &[edit("scrollback_lines", None)]).unwrap();
        assert_saved!(saved, Saved::Unchanged);
        assert!(
            !folder.exists(),
            "a write that changes nothing made its folder"
        );
        assert_eq!(names(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn a_missing_file_is_an_empty_document() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        assert_saved!(
            write_settings(&p, &[edit("scrollback_lines", None)]).unwrap(),
            Saved::Unchanged
        );
        assert!(!p.exists(), "a no-op edit creates no file");
    }
}
