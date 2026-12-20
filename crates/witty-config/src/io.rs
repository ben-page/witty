//! The I/O half: the only code that touches the disk. It loads the config
//! file ([`load`]), watches it for live reload ([`watch`], or
//! [`watch_changes`] to be told of a change without the read) and writes
//! edits back ([`write_settings`], which says how in
//! [`Saved`]), and runs a window's thread for the file ([`SettingsFile`]:
//! debounced saves, the reads in order, the watch), on top of the schema half's pure parse and
//! [`edit_text`](crate::edit_text). The write goes through `witty-platform`'s
//! `replace_file` and `lock_file`.

mod load;
mod settings_file;
mod watch;
mod write;

pub use crate::error::WatchError;
#[cfg(test)]
pub(crate) use load::load_strict;
pub use load::{load, load_with_installed};
pub use settings_file::{SAVE_DELAY, SettingsFile};
pub use watch::{Watcher, watch, watch_changes};
#[cfg(test)]
pub(crate) use write::lock_path;
pub use write::{Saved, write_settings};

mod discovered;
