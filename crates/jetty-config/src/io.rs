//! The I/O half: the only code that touches the disk. It loads the config
//! file ([`load`]), watches it for live reload ([`watch`], or
//! [`watch_changes`] to be told of a change without the read) and writes
//! edits back ([`write_settings`], [`write_setting`], which say how in
//! [`Saved`]), on top of the schema half's pure parse and
//! [`edit_text`](crate::edit_text). The write goes through `jetty-platform`'s
//! `replace_file` and `lock_file`.

mod load;
mod watch;
mod write;

pub use crate::error::WatchError;
pub use load::load;
#[cfg(test)]
pub(crate) use load::load_strict;
pub use watch::{Watcher, watch, watch_changes};
#[cfg(test)]
pub(crate) use write::lock_path;
pub use write::{Saved, write_setting, write_settings};
