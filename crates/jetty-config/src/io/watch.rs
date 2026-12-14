//! Live reload of the config file.

use std::ffi::OsString;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use super::load::load;
use crate::schema::{Loaded, Settings};
use crate::{ConfigError, WatchError};

mod burst;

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
    let file = path.to_owned();
    let mut last = base;
    watch_with(
        path,
        move || {
            let loaded = load(&file, &last);
            last.clone_from(&loaded.settings);
            on_change(loaded);
        },
        spawn_thread,
    )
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

/// Starts `body` on the `jetty-config-watch` thread, detached: it ends when
/// the watcher is dropped.
fn spawn_thread(body: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("jetty-config-watch".to_owned())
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
        if let Ok(ev) = res
            && !matches!(ev.kind, EventKind::Access(_))
            && ev.paths.iter().any(|p| {
                let n = p.file_name();
                n == Some(&name)
                    || filter_target
                        .lock()
                        .is_ok_and(|t| n.is_some() && n == t.as_deref())
            })
        {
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
            // The link may now point elsewhere: move the target watch.
            let Some(inner) = weak.upgrade() else {
                return ControlFlow::Break(());
            };
            if let Ok(mut w) = inner.lock() {
                target.follow(&mut *w, &path, &dir, &target_name);
            }
            drop(inner);
            on_change();
            ControlFlow::Continue(())
        });
    }))
    .map_err(|e| werr(WatchError::Thread(e)))?;
    Ok(Watcher { _inner: inner })
}

/// The second watch: the directory holding a symlinked config file's target.
#[derive(Default)]
struct Target {
    dir: Option<PathBuf>,
}

impl Target {
    /// Re-resolves `path` and moves the second watch to the target's
    /// directory. A dangling link, or a target in the link's own directory,
    /// leaves no second watch. Never unwatches `own_dir`.
    fn follow(
        &mut self,
        watcher: &mut impl notify::Watcher,
        path: &Path,
        own_dir: &Path,
        name: &Mutex<Option<OsString>>,
    ) {
        let resolved = std::fs::canonicalize(path).ok();
        let new_dir = resolved
            .as_deref()
            .and_then(Path::parent)
            .filter(|d| std::fs::canonicalize(own_dir).ok().as_deref() != Some(*d))
            .map(Path::to_owned);
        if let Ok(mut n) = name.lock() {
            *n = resolved
                .as_deref()
                .and_then(Path::file_name)
                .map(OsString::from);
        }
        if new_dir == self.dir {
            return;
        }
        if let Some(old) = self.dir.take() {
            let _ = watcher.unwatch(&old);
        }
        if let Some(d) = new_dir
            && watcher.watch(&d, RecursiveMode::NonRecursive).is_ok()
        {
            self.dir = Some(d);
        }
    }
}

#[cfg(test)]
mod tests;
