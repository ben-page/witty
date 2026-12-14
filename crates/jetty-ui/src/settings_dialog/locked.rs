//! Which of the tables a shortcut is written in has an error in the file
//! ([`LockedBy`]), and the texts that say so: while one does, the Shortcuts
//! and Profiles pages and the Menu shortcut keys and Default profile rows
//! are read-only, and a reload that brings one undoes their edits.

use crate::settings_state::{SettingsFileError, has_error_in};

/// Which of the tables the shortcuts are written in has an error in the
/// file: while one does, the Shortcuts and Profiles pages and the Menu
/// shortcut keys and Default profile rows are read-only, and a reload that
/// brings one undoes their edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LockedBy {
    /// `[keys]` has an error.
    Keys,
    /// `[[profiles]]` has an error.
    Profiles,
    /// Both have.
    Both,
}

impl LockedBy {
    /// What `errors`, the file's last load's, lock; `None` while neither
    /// table has an error.
    pub(crate) fn of(errors: &[SettingsFileError]) -> Option<Self> {
        match (
            has_error_in(errors, "keys"),
            has_error_in(errors, "profiles"),
        ) {
            (false, false) => None,
            (true, false) => Some(Self::Keys),
            (false, true) => Some(Self::Profiles),
            (true, true) => Some(Self::Both),
        }
    }

    /// Which table has the error, as a note on an undone change starts.
    fn cause(self) -> &'static str {
        match self {
            Self::Keys => "config.toml now has an error in [keys]",
            Self::Profiles => "config.toml now has an error in [[profiles]]",
            Self::Both => "[keys] and [[profiles]] have errors in config.toml",
        }
    }

    /// The note on the profile `name` whose changes a reload with this
    /// error undid.
    pub(crate) fn profile_note(self, name: &str) -> String {
        format!("{}; your changes to \"{name}\" were undone.", self.cause())
    }

    /// The line above a read-only page's rows, naming the table(s) in
    /// error.
    pub(crate) fn read_only_line(self) -> &'static str {
        match self {
            Self::Keys => {
                "[keys] has an error in config.toml. Fix it there; this page is read-only until then."
            }
            Self::Profiles => {
                "[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then."
            }
            Self::Both => {
                "[keys] and [[profiles]] have errors in config.toml. Fix them there; this page is read-only until then."
            }
        }
    }

    /// The note on a row whose change a reload with this error undid.
    pub(crate) fn undone_note(self) -> &'static str {
        match self {
            Self::Keys => "config.toml now has an error in [keys]; your change was undone.",
            Self::Profiles => {
                "config.toml now has an error in [[profiles]]; your change was undone."
            }
            Self::Both => {
                "[keys] and [[profiles]] have errors in config.toml; your change was undone."
            }
        }
    }
}
