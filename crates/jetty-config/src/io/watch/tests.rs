//! The watcher's tests: on a real directory, through the system's file watch.

use super::*;

const WAIT: Duration = Duration::from_secs(2);

/// Atomic save: write a temp file, then rename it over the target.
fn save(path: &Path, text: &str) {
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(&tmp, path).unwrap();
}

fn start(path: &Path) -> (Watcher, mpsc::Receiver<Loaded>) {
    start_over(path, Settings::default())
}

/// Watches `path`, the first reload loading over `base`.
fn start_over(path: &Path, base: Settings) -> (Watcher, mpsc::Receiver<Loaded>) {
    let (tx, rx) = mpsc::channel();
    let w = watch(path, base, move |r| {
        let _ = tx.send(r);
    })
    .unwrap();
    (w, rx)
}

/// The next reload's settings, which must have no error.
fn next_good(rx: &mpsc::Receiver<Loaded>) -> Settings {
    let l = rx.recv_timeout(WAIT).unwrap();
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
fn watch_reports_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (_w, rx) = start(&path);

    save(&path, "scrollback_lines = 123\n");
    assert_eq!(next_good(&rx).scrollback_lines, 123);

    // A bad edit is reported as an error...
    save(&path, "scrollback_lines = \n");
    assert!(!rx.recv_timeout(WAIT).unwrap().errors.is_empty());

    // ...and a later good edit recovers.
    save(&path, "scrollback_lines = 7\n");
    assert_eq!(next_good(&rx).scrollback_lines, 7);
}

/// Watches `path` for changes only; each signal arrives as a `()`.
fn start_changes(path: &Path) -> (Watcher, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    let w = watch_changes(path, move || {
        let _ = tx.send(());
    })
    .unwrap();
    (w, rx)
}

#[test]
fn watch_changes_signals_a_write_and_a_rename_over() {
    // It only signals (its callback takes nothing): the reading is the
    // caller's, as its signature says.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (_w, rx) = start_changes(&path);
    std::fs::write(&path, "scrollback_lines = 1\n").unwrap();
    rx.recv_timeout(WAIT).unwrap();
    while rx.try_recv().is_ok() {}
    save(&path, "scrollback_lines = 2\n");
    rx.recv_timeout(WAIT).unwrap();
    // One burst, one signal.
    assert!(rx.recv_timeout(Duration::from_millis(600)).is_err());
}

#[test]
fn a_bad_save_after_a_good_one_keeps_the_good_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut base = Settings::default();
    base.font.size_px = 30.0;
    let (_w, rx) = start_over(&path, base);

    save(&path, "scrollback_lines = 123\n[font]\nsize_px = 20.0\n");
    assert_eq!(next_good(&rx).font.size_px, 20.0);

    // The bad key keeps the last result's value, not the base given at start.
    save(&path, "scrollback_lines = 456\n[font]\nsize_px = 999.0\n");
    let l = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(l.settings.scrollback_lines, 456);
    assert_eq!(l.settings.font.size_px, 20.0);
    let costs: Vec<_> = l.errors.iter().map(ConfigError::key).collect();
    assert_eq!(costs, [Some("font")]);

    // A later good save reports no errors.
    save(&path, "scrollback_lines = 7\n");
    let s = next_good(&rx);
    assert_eq!((s.scrollback_lines, s.font.size_px), (7, 14.0));
}

#[test]
fn watch_reports_atomic_rename_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "scrollback_lines = 1\n").unwrap();
    let (_w, rx) = start(&path);
    save(&path, "scrollback_lines = 42\n");
    assert_eq!(next_good(&rx).scrollback_lines, 42);
}

#[test]
fn watch_creates_missing_dir_and_reports_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jetty").join("config.toml");
    assert!(!path.parent().unwrap().exists());
    let (_w, rx) = start(&path);
    assert!(path.parent().unwrap().is_dir());
    save(&path, "scrollback_lines = 9\n");
    assert_eq!(next_good(&rx).scrollback_lines, 9);
}

#[test]
fn watch_ignores_unrelated_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (_w, rx) = start(&path);
    std::fs::write(dir.path().join("other.toml"), "x = 1\n").unwrap();
    std::fs::write(dir.path().join("config.toml.bak"), "x = 1\n").unwrap();
    // The settings writer's lock file.
    std::fs::write(crate::io::lock_path(&path).unwrap(), "").unwrap();
    // A symlinked config file: its lock sits in the target's directory.
    #[cfg(unix)]
    let (_lw, lrx) = {
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("real.toml"), "").unwrap();
        let link = dir.path().join("link").join("config.toml");
        std::fs::create_dir(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(real.join("real.toml"), &link).unwrap();
        let watched = start(&link);
        let lock = crate::io::lock_path(&link).unwrap();
        assert_eq!(lock, real.join(".real.toml.jetty-lock"));
        std::fs::write(lock, "").unwrap();
        watched
    };
    // Bounded negative wait: longer than the 200 ms debounce.
    assert!(rx.recv_timeout(Duration::from_millis(600)).is_err());
    #[cfg(unix)]
    assert!(lrx.try_recv().is_err());
}

#[cfg(unix)]
#[test]
fn watch_follows_a_symlinked_file() {
    let root = tempfile::tempdir().unwrap();
    let (a, b) = (root.path().join("A"), root.path().join("B"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let real = b.join("real.toml");
    std::fs::write(&real, "scrollback_lines = 1\n").unwrap();
    let link = a.join("config.toml");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (_w, rx) = start(&link);
    save(&real, "scrollback_lines = 11\n");
    assert_eq!(next_good(&rx).scrollback_lines, 11);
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

    let tmp = a.join("config.toml.new");
    std::os::unix::fs::symlink(&other, &tmp).unwrap();
    std::fs::rename(&tmp, &link).unwrap();
    assert_eq!(next_good(&rx).scrollback_lines, 2);

    save(&other, "scrollback_lines = 12\n");
    assert_eq!(next_good(&rx).scrollback_lines, 12);
    // The old target's directory is no longer watched.
    std::fs::write(&real, "scrollback_lines = 99\n").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(600)).is_err());
}
