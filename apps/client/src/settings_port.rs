//! The window's settings port, over [`witty_config::SettingsFile`]: the
//! file's thread and its watch, started here so `witty-ui` starts neither
//! (standards §1.1).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use witty_config::{ConfigError, FileRead, SettingEdit, Settings, SettingsFile};
use witty_ui::SettingsPort;

/// What the file's thread calls when there is something to read.
type Wake = Box<dyn Fn() + Send + Sync>;

/// A wake the slot hands out: cloned under the lock, called after it.
type SharedWake = Arc<dyn Fn() + Send + Sync>;

/// The window's wake, filled by [`SettingsPort::set_wake`] after the file's
/// thread started: the thread calls whatever is in the slot.
type WakeSlot = Arc<Mutex<Option<SharedWake>>>;

/// A [`SettingsPort`] over the settings file's thread. With no thread (it
/// could not start, which is logged) it saves nothing and is not running, so
/// the window says so at its first Save and lets the port go.
pub struct SettingsFilePort {
    #[cfg(target_os = "linux")]
    config: PathBuf,
    file: Option<SettingsFile>,
    state_dir: PathBuf,
    wake: WakeSlot,
}

impl SettingsFilePort {
    /// Starts the file's thread and its watch on `path`. `base` is the
    /// settings the window starts on.
    pub fn start(path: &Path, state_dir: PathBuf, base: Settings) -> Self {
        Self::start_with(path, state_dir, base, SettingsFile::start)
    }

    /// [`Self::start`] over `start`, which tests make unwatched.
    fn start_with(
        path: &Path,
        state_dir: PathBuf,
        base: Settings,
        start: impl FnOnce(&Path, Settings, Duration, Wake) -> Result<SettingsFile, ConfigError>,
    ) -> Self {
        let wake = WakeSlot::default();
        let slot = Arc::clone(&wake);
        let call: Wake = Box::new(move || {
            // Called with the lock released: a panicking wake cannot poison
            // the slot, and a poisoned one is read through.
            let wake = slot.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(wake) = wake {
                wake();
            }
        });
        let file = start(path, base, witty_config::SAVE_DELAY, call)
            .inspect_err(|e| tracing::warn!(error = %e, "settings changes will not be saved"))
            .ok();
        Self {
            #[cfg(target_os = "linux")]
            config: path.to_owned(),
            file,
            state_dir,
            wake,
        }
    }
}

impl SettingsPort for SettingsFilePort {
    #[cfg(target_os = "linux")]
    fn login_start(&self, want: Option<bool>) -> Option<witty_ui::LoginReply> {
        Some(crate::autostart::request(self.config.clone(), want))
    }

    fn discover(&self, installed: witty_config::Installed) {
        if let Some(file) = &self.file {
            file.discover(installed, self.state_dir.clone());
        }
    }

    fn save(&self, edits: Vec<SettingEdit>) {
        if let Some(f) = &self.file {
            f.save(edits);
        }
    }

    fn save_now(&self, edits: Vec<SettingEdit>) -> bool {
        self.file.as_ref().is_some_and(|f| f.save_now(edits))
    }

    fn try_read(&self) -> Option<FileRead> {
        self.file.as_ref().and_then(SettingsFile::try_read)
    }

    fn is_pending(&self, key: &str) -> bool {
        self.file.as_ref().is_some_and(|f| f.is_pending(key))
    }

    fn take_errors(&self) -> Vec<ConfigError> {
        self.file
            .as_ref()
            .map_or_else(Vec::new, SettingsFile::take_errors)
    }

    fn set_wake(&self, wake: Wake) {
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::from(wake));
    }

    fn is_running(&self) -> bool {
        self.file.as_ref().is_some_and(SettingsFile::is_running)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use tempfile::TempDir;
    use witty_config::{SettingEdit, SettingValue, entry};
    use witty_ui::conformance::{
        PortHarness, settings_port_conformance, stop_with_a_panicking_wake,
    };

    use super::*;

    /// A save delay no test outlasts (the harness contract).
    const NEVER: Duration = Duration::from_secs(3600);

    /// The catalogue's edit that sets `tabs.style` to `spelling`.
    fn tab_style(spelling: &str) -> SettingEdit {
        entry("tabs.style")
            .expect("the catalogue has tabs.style")
            .edit(&SettingValue::Str(spelling.into()))
    }

    /// The port over an unwatched file (the watcher's reads of the test's
    /// own writes would arrive at times the test does not control), whose
    /// queued saves wait for `settle`, a Save or the port's end: a stalled
    /// test thread never sees one written early.
    fn port(path: &Path) -> SettingsFilePort {
        SettingsFilePort::start_with(
            path,
            path.with_file_name("state"),
            Settings::default(),
            |path, base, _, wake| SettingsFile::start_unwatched(path, base, NEVER, wake),
        )
    }

    /// Adapters over new, unwatched files, each in its own directory, kept
    /// until the harness goes.
    #[derive(Default)]
    struct AdapterHarness(Vec<TempDir>);

    impl PortHarness for AdapterHarness {
        type Port = SettingsFilePort;
        fn start(&mut self) -> SettingsFilePort {
            let dir = tempfile::tempdir().expect("tempdir");
            // The harness contract: the delay does not run out before `settle`.
            let port = port(&dir.path().join("config.toml"));
            self.0.push(dir);
            port
        }
        fn settle(&self, port: &SettingsFilePort) {
            port.file.as_ref().expect("a file").settle();
        }
        fn stop(&self, port: &SettingsFilePort) {
            // The writer does not catch a panic: a wake that panics ends it,
            // as a failure on its thread would.
            stop_with_a_panicking_wake(port);
        }
    }

    #[test]
    fn the_adapter_meets_the_port_contract() {
        settings_port_conformance(&mut AdapterHarness::default());
    }

    #[test]
    fn a_save_is_answered_and_wakes_what_set_wake_gave() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let port = port(&path);
        let (woken, wakes) = mpsc::channel();
        port.set_wake(Box::new(move || {
            let _ = woken.send(());
        }));
        assert!(port.is_running());
        let edit = tab_style("scroll");
        assert!(port.save_now(vec![edit]));
        wakes
            .recv_timeout(Duration::from_secs(10))
            .expect("the thread wakes the window it was given after it started");
        let read = port.try_read().expect("the Save's read-back");
        assert!(matches!(read, FileRead::Saved(_)), "{read:?}");
        assert!(
            std::fs::read_to_string(&path)
                .expect("written")
                .contains("scroll")
        );
        assert!(port.try_read().is_none(), "one answer");
    }

    #[test]
    fn a_wake_before_set_wake_is_dropped_and_a_later_save_wakes_the_window() {
        let dir = tempfile::tempdir().expect("tempdir");
        let port = port(&dir.path().join("config.toml"));
        // The answer comes with no wake set to call: the Save is still read.
        assert!(port.save_now(vec![tab_style("wrap")]));
        port.file.as_ref().expect("a file").settle();
        assert!(matches!(port.try_read(), Some(FileRead::Saved(_))));
        let (woken, wakes) = mpsc::channel();
        port.set_wake(Box::new(move || {
            let _ = woken.send(());
        }));
        assert!(port.save_now(vec![tab_style("scroll")]));
        wakes
            .recv_timeout(Duration::from_secs(10))
            .expect("the next save wakes the window");
    }

    #[test]
    fn a_save_is_pending_until_written_and_a_port_with_no_file_is_not_running() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let port = port(&path);
        let edit = tab_style("scroll");
        let key = edit.key;
        port.save(vec![edit]);
        assert!(port.is_pending(key), "queued until settle");
        port.file.as_ref().expect("a file").settle();
        assert!(!port.is_pending(key), "written, so no longer pending");
        // A port with no file never had a thread: it accepts no save and is
        // not running.
        let none = SettingsFilePort {
            #[cfg(target_os = "linux")]
            config: path,
            file: None,
            state_dir: PathBuf::default(),
            wake: WakeSlot::default(),
        };
        assert!(!none.is_running());
        assert!(!none.save_now(Vec::new()));
        assert!(none.try_read().is_none());
        assert!(none.take_errors().is_empty());
        assert!(!none.is_pending(key));
    }
}
