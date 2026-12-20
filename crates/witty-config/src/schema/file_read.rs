//! What the settings file's thread hands the window: one read of the file,
//! as data. The thread that makes the reads is [`SettingsFile`](crate::SettingsFile)
//! in the I/O half.

use crate::ConfigError;
use crate::schema::Loaded;

/// One read of the config file, in the order the reads were made.
#[derive(Debug)]
pub enum FileRead {
    /// The watcher saw the file change.
    Reload(Loaded),
    /// A scan applied to the current file, with names added by this window alone.
    Discovered {
        /// The settings including any new profiles.
        file: Loaded,
        /// Names to announce, empty for built-ins and previously seen programs.
        added: Vec<String>,
    },
    /// A Save ([`SettingsFile::save_now`](crate::SettingsFile::save_now)) was answered.
    Saved(SaveOutcome),
}

/// What became of a Save. Either way it carries the file as read after the
/// write, with its errors like any reload's.
#[derive(Debug)]
pub enum SaveOutcome {
    /// Written; the file read back after the write.
    Written(Loaded),
    /// Not written: why, and the file read again after the failure.
    Failed {
        /// Why the write failed.
        error: ConfigError,
        /// The file as read after the failure.
        file: Loaded,
    },
}
