//! Live reload of the config file. `burst` is the debounce loop over an
//! event source; `target` holds the second watch, on a symlinked config
//! file's target directory, and the event filter (`concerns`); `watch_with`
//! builds the watch, and its `spawn` parameter is the seam that starts its
//! thread.

use std::ffi::OsString;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use super::load::load;
use crate::schema::{Loaded, Settings};
use crate::{ConfigError, WatchError};

mod burst;
mod target;

use target::{DirWatch, Target, concerns};

const DEBOUNCE: Duration = Duration::from_millis(200);

/// A failure of the system's file watch, as its message: no `notify` type
/// reaches a public item.
fn backend(e: &notify::Error) -> WatchError {
    WatchError::Backend(e.to_string())
}

/// Keeps the watch alive; dropping it stops watching.
#[derive(Debug)]
pub struct Watcher {
    _inner: Arc<Mutex<RecommendedWatcher>>,
}

/// Watches `path` and calls `on_change` with each reload after each burst of
/// changes, debounced by 200 ms: [`watch_changes`] with a [`load`] on each
/// signal.
///
/// The first reload loads over `base` (what the caller runs on); each later
/// one over the previous reload's settings, so a key that fails keeps the
/// value in use, and a file that is not TOML changes nothing. `on_change`
/// runs on the watcher's own thread.
///
/// # Errors
/// As [`watch_changes`].
pub fn watch(
    path: &Path,
    base: Settings,
    on_change: impl Fn(Loaded) + Send + 'static,
) -> Result<Watcher, ConfigError> {
    watch_with(
        path,
        reloader(path.to_owned(), base, on_change),
        spawn_thread,
    )
}

/// The reload behind [`watch`]: each call loads `file` over the previous
/// call's settings (the first over `base`) and hands the result to
/// `on_change`.
fn reloader(file: PathBuf, base: Settings, on_change: impl Fn(Loaded)) -> impl FnMut() {
    let mut last = base;
    move || {
        let loaded = load(&file, &last);
        last.clone_from(&loaded.settings);
        on_change(loaded);
    }
}

/// Watches `path` and calls `on_change` once after each burst of changes,
/// debounced by 200 ms. It only signals: the file is not read, so a caller
/// that must order its reads (the settings writer) reads it itself.
///
/// The parent directory is watched (editors save via rename) and events are
/// filtered by file name, so the file may be created after this call. A
/// missing parent directory is created (`create_dir_all`) so live reload works
/// on first run. If `path` is a symlink, the directory of its target is
/// watched too (and moved when the link is re-pointed), since edits land
/// there. Only the final resolved directory is watched: a dangling link whose
/// target appears later, and the intermediate links of a chain, are not
/// noticed until the link's own directory sees an event. `on_change` runs on
/// the watcher's own thread.
///
/// # Errors
/// [`ConfigError::Watch`] if the watch cannot be established, with its
/// [`WatchError`].
pub fn watch_changes(
    path: &Path,
    on_change: impl Fn() + Send + 'static,
) -> Result<Watcher, ConfigError> {
    watch_with(path, on_change, spawn_thread)
}

/// Starts `body` on the `witty-config-watch` thread, detached: it ends when
/// the watcher is dropped.
fn spawn_thread(body: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("witty-config-watch".to_owned())
        .spawn(body)
        .map(|_detached| ())
}

/// The watch behind [`watch`] and [`watch_changes`]: `on_change` runs on the
/// thread `spawn` starts (theirs: [`spawn_thread`]) after each debounced
/// burst, after the target watch has followed a re-pointed link.
fn watch_with(
    path: &Path,
    mut on_change: impl FnMut() + Send + 'static,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<()>,
) -> Result<Watcher, ConfigError> {
    let werr = |source: WatchError| ConfigError::Watch {
        path: path.to_owned(),
        source,
    };
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_owned(),
        _ => PathBuf::from("."),
    };
    let Some(name) = path.file_name().map(std::ffi::OsStr::to_owned) else {
        return Err(werr(WatchError::NoFileName));
    };
    std::fs::create_dir_all(&dir).map_err(|source| {
        werr(WatchError::CreateDir {
            dir: dir.clone(),
            source,
        })
    })?;
    let (tx, rx) = mpsc::channel::<()>();
    // The target file's name while the config file is a symlink (else unset).
    let target_name = Arc::new(Mutex::new(None::<OsString>));
    let filter_target = Arc::clone(&target_name);
    let mut inner = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        // The lock is held for the filter only, never across the send.
        let concerned = {
            let target = filter_target.lock().ok();
            concerns(&ev, &name, target.as_ref().and_then(|t| t.as_deref()))
        };
        if concerned {
            let _ = tx.send(());
        }
    })
    .map_err(|e| werr(backend(&e)))?;
    inner
        .watch(&dir, RecursiveMode::NonRecursive)
        .map_err(|e| werr(backend(&e)))?;
    let mut target = Target::default();
    target.follow(&mut inner, path, &dir, &target_name);

    let inner = Arc::new(Mutex::new(inner));
    let weak = Arc::downgrade(&inner);
    let path = path.to_owned();
    spawn(Box::new(move || {
        let mut rx = rx;
        // Ends when the watcher (and with it the sender) is dropped.
        burst::run(&mut rx, DEBOUNCE, || {
            burst_end(
                &weak,
                &mut target,
                &path,
                &dir,
                &target_name,
                &mut on_change,
            )
        });
    }))
    .map_err(|e| werr(WatchError::Thread(e)))?;
    Ok(Watcher { _inner: inner })
}

/// What the watcher's thread does at the end of each burst: moves the target
/// watch (the link may now point elsewhere), then calls `on_change`. It
/// breaks, with no call, when the watcher is already dropped: the burst
/// ended before `notify`'s own thread dropped the sender.
fn burst_end<W: DirWatch>(
    weak: &Weak<Mutex<W>>,
    target: &mut Target,
    path: &Path,
    dir: &Path,
    target_name: &Mutex<Option<OsString>>,
    on_change: &mut impl FnMut(),
) -> ControlFlow<()> {
    let Some(inner) = weak.upgrade() else {
        return ControlFlow::Break(());
    };
    if let Ok(mut w) = inner.lock() {
        target.follow(&mut *w, path, dir, target_name);
    }
    drop(inner);
    on_change();
    ControlFlow::Continue(())
}

#[cfg(test)]
mod tests;
