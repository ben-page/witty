//! The window's way to the settings file: a port `apps/client` fills with an
//! adapter over [`witty_config::SettingsFile`] (its thread and its watch).
//! The UI names no file call (`layering.rs` holds that); a call here queues
//! and returns, so the render loop never waits on the disk.
//!
//! `conformance` is the trait's contract suite, which every implementation's
//! tests run (under `cfg(test)` and the `conformance` feature); `fake` holds
//! the test ports (in tests only).

use std::any::Any;

use witty_config::{ConfigError, FileRead, SettingEdit};

/// One read or change of the desktop login entry. The window only polls it.
pub type LoginReply = std::sync::mpsc::Receiver<Result<bool, String>>;

/// Saves the window's settings choices and hands back every read of the
/// config file.
///
/// Every implementation's tests run the contract suite,
/// `witty_ui::conformance::settings_port_conformance` (the `conformance`
/// feature).
pub trait SettingsPort: Any {
    /// Read the login entry or apply an explicit choice independently of the
    /// settings file. Unsupported desktops return no receiver.
    fn login_start(&self, _want: Option<bool>) -> Option<LoginReply> {
        None
    }

    /// Queues `edits`; they are written together after the adapter's delay,
    /// the last edit of each key winning.
    fn save(&self, edits: Vec<SettingEdit>);

    /// Queues `edits` as one write at once (the settings dialog's Save); the
    /// outcome comes from [`Self::try_read`] as one [`FileRead::Saved`].
    /// False if nothing will answer.
    #[must_use]
    fn save_now(&self, edits: Vec<SettingEdit>) -> bool;

    /// Queues a scan from the server. Its read-back comes from
    /// [`Self::try_read`] as one [`FileRead::Discovered`].
    fn discover(&self, installed: witty_config::Installed);

    /// The next unread reload, Save or discovery, in the order the file was read.
    fn try_read(&self) -> Option<FileRead>;

    /// Whether a write that names the catalogue key `key` is queued or
    /// running.
    fn is_pending(&self, key: &str) -> bool;

    /// The write errors since the last call.
    fn take_errors(&self) -> Vec<ConfigError>;

    /// Sets what the adapter calls, from any thread, when there is
    /// something to read or a write failed. It must not block. A later call
    /// replaces it: only the last wake given is called.
    fn set_wake(&self, wake: Box<dyn Fn() + Send + Sync>);

    /// Whether the adapter can still write and read. When it cannot, a
    /// Save no one will answer is failed and the window lets the port go:
    /// `save_now` says false, a `save` is dropped (its key is not pending),
    /// and the reads made before can still be taken.
    #[must_use]
    fn is_running(&self) -> bool;
}

#[cfg(any(test, feature = "conformance"))]
pub(crate) mod conformance;
#[cfg(test)]
pub(crate) mod fake;
