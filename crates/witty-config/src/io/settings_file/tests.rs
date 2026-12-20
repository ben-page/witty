//! The settings file's thread: its queue, its batches and its reads of the file.

use std::sync::mpsc::{self, Receiver};

use super::*;
use crate::schema::test_support::{font_size, panel_open, panel_width, tab_position, tab_style};
use crate::schema::{SettingValue, TabStyle, entry};

/// How long a test waits for the writer thread or the watcher.
const WAIT: Duration = Duration::from_secs(10);

/// A delay no test lets pass: a change is written only by a stop or a barrier.
const NEVER: Duration = Duration::from_secs(3600);

/// The delay of tests that do not look at it; `settle` ends the wait.
const DELAY: Duration = Duration::from_millis(500);

/// What a test's wake callback sends, once per call.
type Wakes = Receiver<()>;

fn wake_into() -> (Box<dyn Fn() + Send + Sync>, Wakes) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let wake = move || {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(());
        }
    };
    (Box::new(wake), rx)
}

/// A file on `path` with no watcher, its reads loading over the default
/// settings, and the channel of its wake calls.
fn start(path: &Path, delay: Duration) -> (SettingsFile, Wakes) {
    let (wake, wakes) = wake_into();
    let w = SettingsFile::start_unwatched(path, Settings::default(), delay, wake).expect("start");
    (w, wakes)
}

/// The next read, waiting for the wake the thread makes after it sends one.
fn next_read(w: &SettingsFile, wakes: &Wakes) -> FileRead {
    loop {
        if let Some(read) = w.try_read() {
            return read;
        }
        wakes.recv_timeout(WAIT).expect("a read");
    }
}

/// The next read, which must be a reload; its settings.
fn next_reload(w: &SettingsFile, wakes: &Wakes) -> Loaded {
    match next_read(w, wakes) {
        FileRead::Reload(loaded) => loaded,
        other @ (FileRead::Saved(_) | FileRead::Discovered { .. }) => {
            panic!("a reload, not {other:?}")
        }
    }
}

/// The next read, which must be a Save's outcome.
fn next_saved(w: &SettingsFile, wakes: &Wakes) -> SaveOutcome {
    match next_read(w, wakes) {
        FileRead::Saved(outcome) => outcome,
        other @ (FileRead::Reload(_) | FileRead::Discovered { .. }) => {
            panic!("a Save's outcome, not {other:?}")
        }
    }
}

fn font(px: f32) -> Vec<SettingEdit> {
    vec![font_size(px)]
}

#[test]
fn the_writer_reports_a_save_pending_until_the_file_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, _wakes) = start(&path, NEVER);
    assert!(!w.is_pending("font.size_px"));
    w.save(font(15.0));
    assert!(w.is_pending("font.size_px"));
    assert!(!w.is_pending("tabs.style"));
    assert!(!w.is_pending("tabs.position"));
    assert!(!w.is_pending("activity_panel.width_px"));
    w.settle();
    assert!(!w.is_pending("font.size_px"), "the write finished");
    assert!(
        std::fs::read_to_string(&path)
            .expect("written")
            .contains("15")
    );
}

#[test]
fn a_saved_panel_width_is_pending_under_its_own_setting_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (w, _wakes) = start(&dir.path().join("config.toml"), NEVER);
    w.save(vec![panel_width(400.0)]);
    assert!(w.is_pending("activity_panel.width_px"));
    assert!(!w.is_pending("font.size_px"));
    w.settle();
    assert!(!w.is_pending("activity_panel.width_px"));
}

fn font_edit() -> SettingEdit {
    entry("font.size_px")
        .expect("catalogue entry")
        .edit(&SettingValue::Float(16.0))
}

#[test]
fn a_batch_answers_with_the_file_read_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, wakes) = start(&path, DELAY);
    std::fs::write(&path, "[tabs]\nstyle = \"scroll\"\n").expect("seed");
    assert!(w.save_now(vec![font_edit()]));
    let outcome = next_saved(&w, &wakes);
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.contains("size_px = 16"), "{text}");
    // The answer carries the whole file as read back after the write.
    let SaveOutcome::Written(Loaded {
        settings, errors, ..
    }) = outcome
    else {
        panic!("the file read back: {outcome:?}");
    };
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(settings.font.size_px.to_bits(), 16.0f32.to_bits());
    assert_eq!(
        settings.tabs.style,
        TabStyle::Scroll,
        "the rest of the file"
    );
    assert_eq!(settings, crate::load(&path, &Settings::default()).settings);
}

#[test]
fn a_batch_that_cannot_parse_the_file_answers_with_the_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let bad = "[font\nsize_px = \n";
    std::fs::write(&path, bad).expect("seed");
    let (w, wakes) = start(&path, DELAY);
    assert!(w.save_now(vec![font_edit()]));
    let outcome = next_saved(&w, &wakes);
    assert!(
        matches!(
            &outcome,
            SaveOutcome::Failed {
                error: ConfigError::Parse { .. },
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), bad);
}

#[test]
fn a_failed_batch_answers_with_the_file_read_again() {
    // The write is refused (the table it edits stays broken), and the
    // answer carries the file as it is, read after the failure.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let text = "scrollback_lines = 9\n[tabs]\nstyle = \"nope\"\nposition = \"nope\"\n";
    std::fs::write(&path, text).expect("seed");
    let (w, wakes) = start(&path, DELAY);
    let edit = entry("tabs.style")
        .expect("catalogue entry")
        .edit(&SettingValue::Str("scroll".into()));
    assert!(w.save_now(vec![edit]));
    let SaveOutcome::Failed { error, file } = next_saved(&w, &wakes) else {
        panic!("the write fails");
    };
    assert!(error.to_string().contains("config.toml:"), "{error}");
    assert_eq!(file.settings.scrollback_lines, 9, "the file as it is");
    assert!(!file.errors.is_empty(), "with its errors");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), text);
}

#[test]
fn a_reload_sends_the_files_current_settings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, wakes) = start(&path, DELAY);
    let reload = w.reloader();
    std::fs::write(&path, "scrollback_lines = 7\n").expect("seed");
    reload();
    let loaded = next_reload(&w, &wakes);
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.settings.scrollback_lines, 7);
    // Each read loads over the one before: a key that fails keeps it.
    std::fs::write(&path, "scrollback_lines = 8\n[font]\nsize_px = 999.0\n").expect("edit");
    reload();
    let loaded = next_reload(&w, &wakes);
    assert_eq!(loaded.settings.scrollback_lines, 8);
    assert_eq!(loaded.settings.font.size_px.to_bits(), 14.0f32.to_bits());
    assert!(!loaded.errors.is_empty());
}

#[test]
fn a_reload_while_changes_wait_is_sent_at_once_and_writes_nothing() {
    // The worker runs here, on jobs queued before it starts: a change,
    // then a reload while the change waits out the delay, then the stop.
    // No thread and no clock: `recv_timeout` hands back a queued job
    // before it looks at the deadline.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "scrollback_lines = 7\n").expect("seed");
    let change = font(15.0);
    let (jobs_tx, jobs) = mpsc::channel();
    for job in [Job::Change(change.clone()), Job::Reload, Job::Stop] {
        jobs_tx.send(job).expect("queued");
    }
    let (reads_tx, reads) = mpsc::channel();
    let pending = Arc::new(Pending::default());
    // As `SettingsFile::save` counts it.
    pending.add(change[0].key);
    Worker {
        defaults: Settings::default(),
        scan: None,
        using_builtins: false,
        path: path.clone(),
        last: Settings::default(),
        delay: NEVER,
        reads: reads_tx,
        wake: Arc::new(|| {}),
        errors: Arc::default(),
        pending: Arc::clone(&pending),
    }
    .run(&jobs);
    // One read, made before the queued change was written: the file still
    // had the old size.
    let read: Vec<_> = reads.try_iter().collect();
    let [FileRead::Reload(loaded)] = read.as_slice() else {
        panic!("one reload: {read:?}");
    };
    assert_eq!(loaded.settings.scrollback_lines, 7);
    assert_eq!(loaded.settings.font.size_px.to_bits(), 14.0f32.to_bits());
    // The stop wrote the change, and it is no longer pending.
    assert!(!pending.is_pending("font.size_px"));
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.contains("15"), "{text}");
}

#[test]
fn a_reload_asked_after_a_batch_arrives_after_its_answer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, wakes) = start(&path, DELAY);
    assert!(w.save_now(vec![font_edit()]));
    w.reloader()();
    let SaveOutcome::Written(saved) = next_saved(&w, &wakes) else {
        panic!("written");
    };
    let reloaded = next_reload(&w, &wakes);
    assert_eq!(saved.settings.font.size_px.to_bits(), 16.0f32.to_bits());
    assert_eq!(reloaded.settings, saved.settings);
}

#[test]
fn dropping_the_writer_flushes_while_a_reloader_lives() {
    // The watcher keeps a reloader (a sender) for as long as it runs;
    // shutdown must not wait for it.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, _wakes) = start(&path, DELAY);
    let reload = w.reloader();
    w.save(font(15.0));
    let (done, dropped) = mpsc::channel();
    std::thread::spawn(move || {
        drop(w);
        let _ = done.send(());
    });
    dropped.recv_timeout(WAIT).expect("the drop returns");
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.contains("15"), "{text}");
    // A reload asked of a stopped writer is dropped.
    reload();
}

#[test]
fn the_watch_reads_through_the_writer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (wake, wakes) = wake_into();
    let w = SettingsFile::start(&path, Settings::default(), DELAY, wake).expect("start");
    std::fs::write(&path, "scrollback_lines = 11\n").expect("edit");
    assert!(w.watcher.is_some(), "the watch started");
    assert_eq!(next_reload(&w, &wakes).settings.scrollback_lines, 11);
}

#[test]
fn coalesce_keeps_the_last_of_each_kind() {
    let got = coalesce(vec![
        font_size(15.0),
        tab_style("scroll"),
        font_size(16.0),
        tab_position("bottom"),
        tab_style("wrap"),
        tab_position("top"),
        font_size(17.0),
    ]);
    assert_eq!(
        got,
        vec![font_size(17.0), tab_style("wrap"), tab_position("top"),]
    );
}

/// Runs `f` and fails if it has not returned within [`WAIT`].
fn returns_in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(WAIT).expect("it returned")
}

/// `w` after its barrier answered; fails if that takes longer than [`WAIT`].
fn settled(w: SettingsFile) -> SettingsFile {
    returns_in_time(move || {
        w.settle();
        w
    })
}

#[test]
fn a_barrier_answers_after_every_earlier_job() {
    // Behind a debounced change: the change is written before the answer,
    // though its delay has not passed.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, _wakes) = start(&path, NEVER);
    w.save(font(15.0));
    let w = settled(w);
    assert!(!w.is_pending("font.size_px"));
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.contains("15"), "{text}");
    // Behind a Save and a reload: both are done, and their reads queued.
    assert!(w.save_now(vec![font_edit()]));
    w.reloader()();
    let w = settled(w);
    assert!(matches!(w.try_read(), Some(FileRead::Saved(_))));
    assert!(matches!(w.try_read(), Some(FileRead::Reload(_))));
    assert!(w.try_read().is_none());

    // Behind a failing write: answered, and the failure is kept.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[tabs]\nstyle = \"nope\"\nposition = \"nope\"\n").expect("seed");
    let (w, _wakes) = start(&path, NEVER);
    w.save(vec![tab_style("scroll")]);
    let w = settled(w);
    assert!(!w.is_pending("tabs.style"), "the failed write is done");
    assert_eq!(w.take_errors().len(), 1);
    assert!(w.take_errors().is_empty(), "taken once");

    // After the thread stopped: nothing will answer, and the caller is not held.
    let dir = tempfile::tempdir().expect("tempdir");
    let (w, _wakes) = start(&dir.path().join("config.toml"), NEVER);
    w.tx.send(Job::Stop).expect("queued");
    returns_in_time(move || {
        w.settle();
        w.settle();
        while w.is_running() {
            std::thread::yield_now();
        }
    });
}

#[test]
fn nothing_is_written_before_the_delay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let (w, wakes) = start(&path, NEVER);
    w.save(font(15.0));
    // A read made after the change was queued: the thread has taken the
    // change by the time it answers, and has not written it.
    w.reloader()();
    next_reload(&w, &wakes);
    assert!(!path.exists(), "nothing written");
    assert!(w.is_pending("font.size_px"), "still waiting out the delay");
    // Only the stop writes it.
    drop(w);
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.contains("15"), "{text}");
}

#[test]
fn a_batch_of_changes_keeps_one_unlocked_reason_and_every_error() {
    let edits = vec![
        font_size(15.0),
        tab_style("scroll"),
        tab_position("bottom"),
        panel_open(true),
    ];
    let failed = |e: &SettingEdit| ConfigError::Io {
        path: PathBuf::from(e.key),
        source: io::Error::other("full disk"),
    };
    let mut written = Vec::new();
    let (unlocked, errors) = write_each(&edits, |e| {
        written.push(e.clone());
        match e.key {
            "font.size_px" => Ok(Saved::Unlocked(io::Error::other("first"))),
            "tabs.style" => Ok(Saved::Unlocked(io::Error::other("second"))),
            "tabs.position" => Err(failed(e)),
            _ => Ok(Saved::Locked),
        }
    });
    // Every edit is written, in order, whatever the one before gave.
    assert_eq!(written, edits);
    // The batch logs the first reason, once.
    assert_eq!(unlocked.map(|e| e.to_string()).as_deref(), Some("first"));
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        matches!(&errors[0], ConfigError::Io { path, .. } if path.to_string_lossy() == "tabs.position"),
        "{errors:?}"
    );
    // Nothing unlocked, nothing failed.
    let (unlocked, errors) = write_each(&edits, |_| Ok(Saved::Locked));
    assert!(unlocked.is_none() && errors.is_empty());
}

#[test]
fn discovered_builtins_follow_the_scan_across_reloads_and_default_profile_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (worker, wakes) = start(&path, NEVER);
    let mut scan = Installed::default();
    scan.shells
        .push(crate::InstalledShell::new("zsh", "Zsh", "/usr/bin/zsh"));
    worker.discover(scan.clone(), dir.path().to_owned());
    let FileRead::Discovered { file, added } = next_read(&worker, &wakes) else {
        panic!("expected scan")
    };
    assert_eq!(file.settings.profiles, builtin_profiles(&scan));
    assert_eq!(added, [] as [String; 0]);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    worker.reloader()();
    assert_eq!(
        next_reload(&worker, &wakes).settings.profiles,
        builtin_profiles(&scan)
    );
    let edit = entry("default_profile")
        .unwrap()
        .edit(&SettingValue::Str("Zsh".into()));
    assert!(worker.save_now(vec![edit]));
    let SaveOutcome::Written(saved) = next_saved(&worker, &wakes) else {
        panic!("expected save")
    };
    assert_eq!(saved.settings.default_profile_index(), 1);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("profiles"));
}

#[test]
fn a_failed_reservation_leaves_the_first_profile_save_unwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (worker, wakes) = start(&path, NEVER);
    let mut scan = Installed::default();
    scan.shells
        .push(crate::InstalledShell::new("zsh", "Zsh", "/usr/bin/zsh"));
    worker.discover(scan.clone(), dir.path().to_owned());
    let FileRead::Discovered { file, .. } = next_read(&worker, &wakes) else {
        panic!("expected scan")
    };
    let shell = file.settings.profiles[0].clone();
    let edit = SettingEdit::profiles(vec![crate::ProfileWrite::new(
        Some(shell.clone()),
        shell.clone(),
    )]);
    std::fs::write(dir.path().join("discovered-profiles.json"), "invalid").unwrap();
    assert!(worker.save_now(vec![edit]));
    assert!(matches!(
        next_saved(&worker, &wakes),
        SaveOutcome::Failed { .. }
    ));
    assert!(!path.exists());
}

#[test]
fn deleting_a_builtin_on_the_first_save_keeps_it_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (worker, wakes) = start(&path, NEVER);
    let mut scan = Installed::default();
    scan.shells
        .push(crate::InstalledShell::new("zsh", "Zsh", "/usr/bin/zsh"));
    worker.discover(scan.clone(), dir.path().to_owned());
    let FileRead::Discovered { file, .. } = next_read(&worker, &wakes) else {
        panic!("expected scan")
    };
    let shell = file.settings.profiles[0].clone();
    let edit = SettingEdit::profiles(vec![crate::ProfileWrite::new(
        Some(shell.clone()),
        shell.clone(),
    )]);
    assert!(worker.save_now(vec![edit]));
    let SaveOutcome::Written(saved) = next_saved(&worker, &wakes) else {
        panic!("expected save")
    };
    assert_eq!(saved.settings.profiles, std::slice::from_ref(&shell));
    worker.discover(scan, dir.path().to_owned());
    let FileRead::Discovered { file, added } = next_read(&worker, &wakes) else {
        panic!("expected scan")
    };
    assert_eq!(added, [] as [String; 0]);
    assert_eq!(file.settings.profiles, [shell]);
}

#[test]
fn a_skipped_scan_never_records_an_unseen_profile_on_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[[profiles]]\nname=''\n").unwrap();
    let (worker, wakes) = start(&path, NEVER);
    let mut scan = Installed::default();
    scan.shells
        .push(crate::InstalledShell::new("zsh", "Zsh", "/usr/bin/zsh"));
    worker.discover(scan.clone(), dir.path().to_owned());
    assert!(matches!(
        next_read(&worker, &wakes),
        FileRead::Discovered { .. }
    ));
    std::fs::write(&path, "[[profiles]]\nname='Work'\n").unwrap();
    worker.reloader()();
    let work = next_reload(&worker, &wakes).settings.profiles[0].clone();
    let mut changed = work.clone();
    changed.name = "Office".into();
    assert!(
        worker.save_now(vec![SettingEdit::profiles(vec![crate::ProfileWrite::new(
            Some(work),
            changed
        )])])
    );
    assert!(matches!(
        next_saved(&worker, &wakes),
        SaveOutcome::Written(_)
    ));
    worker.discover(scan, dir.path().to_owned());
    let FileRead::Discovered { added, .. } = next_read(&worker, &wakes) else {
        panic!("expected scan")
    };
    assert_eq!(added, ["Zsh"]);
}
