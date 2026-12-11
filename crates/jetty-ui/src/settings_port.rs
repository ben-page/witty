//! The window's way to the settings file: a port `apps/client` fills with an
//! adapter over [`jetty_config::SettingsFile`] (its thread and its watch).
//! The UI names no file call (`layering.rs` holds that); a call here queues
//! and returns, so the render loop never waits on the disk.

use jetty_config::{ConfigError, FileRead, SettingEdit};

/// Saves the window's settings choices and hands back every read of the
/// config file.
pub trait SettingsPort {
    /// Queues `edits`; they are written together after the adapter's delay,
    /// the last edit of each key winning.
    fn save(&self, edits: Vec<SettingEdit>);

    /// Queues `edits` as one write at once (the settings dialog's Save); the
    /// outcome comes from [`Self::try_read`] as one [`FileRead::Saved`].
    /// False if nothing will answer.
    #[must_use]
    fn save_now(&self, edits: Vec<SettingEdit>) -> bool;

    /// The next read of the file the window has not taken (a reload or a
    /// Save's read-back), in the order they were made.
    fn try_read(&self) -> Option<FileRead>;

    /// Whether a write that names the catalogue key `key` is queued or
    /// running.
    fn is_pending(&self, key: &str) -> bool;

    /// The write errors since the last call.
    fn take_errors(&self) -> Vec<ConfigError>;

    /// Sets what the adapter calls, from any thread, when there is
    /// something to read or a write failed. It must not block.
    fn set_wake(&self, wake: Box<dyn Fn() + Send + Sync>);

    /// Whether the adapter can still write and read. When it cannot, a
    /// Save no one will answer is failed and the window lets the port go.
    #[must_use]
    fn is_running(&self) -> bool;

    /// The test fake behind this port, if it is one: a test reaches the
    /// port it gave the window through the window's own handle.
    #[cfg(test)]
    fn test_fake(&self) -> Option<&dyn std::any::Any> {
        None
    }
}

#[cfg(test)]
pub(crate) mod fake;
