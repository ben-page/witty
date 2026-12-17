//! The watcher's tests: the reload chain driven directly, and a few positive
//! checks on a real directory through the system's file watch.

use super::*;

/// How long a real watch may take to report; only positive waits use it.
const WAIT: Duration = Duration::from_secs(10);

/// Atomic save: write a temp file, then rename it over the target.
fn save(path: &Path, text: &str) {
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(&tmp, path).unwrap();
}

/// Watches `path`, the first reload loading over the defaults.
fn start(path: &Path) -> (Watcher, mpsc::Receiver<Loaded>) {
    let (tx, rx) = mpsc::channel();
    let w = watch(path, Settings::default(), move |r| {
        let _ = tx.send(r);
    })
    .unwrap();
    (w, rx)
}

/// The next reload's settings, which must have no error.
fn next_good(rx: &mpsc::Receiver<Loaded>, wait: Duration) -> Settings {
    let l = rx.recv_timeout(wait).unwrap();
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    l.settings
}

/// The error `watch` gives for `path`; it must fail.
fn refused(path: &Path) -> ConfigError {
    watch(path, Settings::default(), |_| {}).unwrap_err()
}

#[test]
fn a_path_with_no_file_name_is_its_own_error() {
    for path in ["", "/", ".."] {
        let err = refused(Path::new(path));
        assert!(
            matches!(&err, ConfigError::Watch { path: p, source: WatchError::NoFileName }
                if p == Path::new(path)),
            "{path:?}: {err:?}"
        );
        assert!(err.to_string().contains("no file name"), "{err}");
    }
    // A file where the parent directory should be: the directory cannot
    // be created, which is its own case too.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let path = file.join("config.toml");
    let err = refused(&path);
    assert!(
        matches!(&err, ConfigError::Watch { source: WatchError::CreateDir { dir, .. }, .. }
            if dir == &file),
        "{err:?}"
    );
    assert!(
        err.to_string().contains("cannot create the directory"),
        "{err}"
    );
}

#[test]
fn a_thread_that_cannot_start_is_its_own_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let err = watch_with(
        &path,
        || {},
        |_body| Err(std::io::Error::other("no thread")),
    )
    .unwrap_err();
    assert!(
        matches!(
            &err,
            ConfigError::Watch {
                source: WatchError::Thread(_),
                ..
            }
        ),
        "{err:?}"
    );
    assert!(
        err.to_string().contains("cannot start the reload thread"),
        "{err}"
    );
}

#[test]
fn reloads_load_over_the_last_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut base = Settings::default();
    base.font.size_px = 30.0;
    let (tx, rx) = mpsc::channel();
    let mut reload = reloader(path.clone(), base, move |l| {
        let _ = tx.send(l);
    });
    // Saves `text`, reloads, and gives the one result handed on.
    let mut next = |text: &str| {
        save(&path, text);
        reload();
        let l = rx.try_recv().unwrap();
        // One reload, one result: nothing else is queued.
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        l
    };

    let s = next("scrollback_lines = 123\n[font]\nsize_px = 20.0\n");
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    assert_eq!(
        (s.settings.scrollback_lines, s.settings.font.size_px),
        (123, 20.0)
    );

    // The bad key keeps the last result's value, not the base given at start.
    let l = next("scrollback_lines = 456\n[font]\nsize_px = 999.0\n");
    assert_eq!(l.settings.scrollback_lines, 456);
    assert_eq!(l.settings.font.size_px, 20.0);
    let costs: Vec<_> = l.errors.iter().map(ConfigError::key).collect();
    assert_eq!(costs, [Some("font")]);

    // A file that is not TOML is reported as an error and changes nothing...
    let l = next("scrollback_lines = \n");
    assert!(!l.errors.is_empty());
    assert_eq!(
        (l.settings.scrollback_lines, l.settings.font.size_px),
        (456, 20.0)
    );

    // ...and a later good save recovers, with no errors.
    let s = next("scrollback_lines = 7\n");
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    assert_eq!(
        (s.settings.scrollback_lines, s.settings.font.size_px),
        (7, 14.0)
    );
}

#[test]
fn watch_reports_atomic_rename_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "scrollback_lines = 1\n").unwrap();
    let (_w, rx) = start(&path);
    save(&path, "scrollback_lines = 42\n");
    assert_eq!(next_good(&rx, WAIT).scrollback_lines, 42);
}

#[test]
fn watch_creates_missing_dir_and_reports_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("witty").join("config.toml");
    assert!(!path.parent().unwrap().exists());
    let (_w, rx) = start(&path);
    assert!(path.parent().unwrap().is_dir());
    save(&path, "scrollback_lines = 9\n");
    assert_eq!(next_good(&rx, WAIT).scrollback_lines, 9);
}

#[cfg(unix)]
#[test]
fn watch_follows_a_retargeted_symlink() {
    let root = tempfile::tempdir().unwrap();
    let (a, b, c) = (
        root.path().join("A"),
        root.path().join("B"),
        root.path().join("C"),
    );
    for d in [&a, &b, &c] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (real, other) = (b.join("real.toml"), c.join("real.toml"));
    std::fs::write(&real, "scrollback_lines = 1\n").unwrap();
    std::fs::write(&other, "scrollback_lines = 2\n").unwrap();
    let link = a.join("config.toml");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (_w, rx) = start(&link);

    // A split burst can report the previous save again.
    let wait_for = |wanted| {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let left = deadline
                .checked_duration_since(std::time::Instant::now())
                .expect("timed out waiting for the new scrollback size");
            if next_good(&rx, left).scrollback_lines == wanted {
                break;
            }
        }
    };

    let tmp = a.join("config.toml.new");
    std::os::unix::fs::symlink(&other, &tmp).unwrap();
    std::fs::rename(&tmp, &link).unwrap();
    wait_for(2);

    save(&other, "scrollback_lines = 12\n");
    wait_for(12);
}

/// Runs the thread body's loop over `script`, its burst end on `weak`; the
/// number of `on_change` calls.
fn burst_ends(script: &mut burst::tests::Script, weak: &Weak<Mutex<target::tests::Dirs>>) -> usize {
    let (path, dir) = (PathBuf::from("/nowhere/config.toml"), Path::new("/nowhere"));
    let (mut target, name) = (Target::default(), Mutex::new(None));
    let mut changes = 0;
    burst::run(script, DEBOUNCE, || {
        burst_end(weak, &mut target, &path, dir, &name, &mut || changes += 1)
    });
    changes
}

#[test]
fn a_watcher_dropped_mid_burst_gives_no_reload() {
    use burst::Next::{Event, Quiet};
    let mut script = burst::tests::Script::new([Event, Quiet, Event, Quiet]);
    let changes = burst_ends(&mut script, &Weak::new());
    assert_eq!(changes, 0);
    assert_eq!(script.asks, [None, Some(DEBOUNCE)]);
    assert_eq!(script.next.len(), 2);
}

#[test]
fn a_live_watcher_gives_a_reload_after_each_burst() {
    use burst::Next::{Closed, Event, Quiet};
    let live = Arc::new(Mutex::new(target::tests::Dirs::default()));
    let mut script = burst::tests::Script::new([Event, Quiet, Closed]);
    let changes = burst_ends(&mut script, &Arc::downgrade(&live));
    assert_eq!(changes, 1);
    assert!(script.next.is_empty());
}
