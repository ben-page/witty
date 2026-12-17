//! Which of the tables the shortcuts are written in or checked against has
//! an error in the file ([`LockedBy`]), and the texts that say so: while one
//! does, the Shortcuts and Profiles pages and the Menu shortcut keys and
//! Default profile rows are read-only, and a reload that brings one undoes
//! their edits.

use crate::settings_state::{SettingsFileError, has_error_in};

/// Which of `[keys]`, `[[profiles]]` and `[menus]` has an error in the
/// file. The writer checks `[[profiles]]` against `[keys]` and both against
/// `[menus]` (shortcut clashes, menu chords), reading a table in error as
/// its defaults, so no shortcut or profile edit is safe to save while one
/// has: the Shortcuts and Profiles pages and the Menu shortcut keys and
/// Default profile rows are read-only, and a reload that brings one undoes
/// their edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LockedBy {
    /// `[keys]` has an error.
    Keys,
    /// `[[profiles]]` has an error.
    Profiles,
    /// `[menus]` has an error.
    Menus,
    /// `[keys]` and `[[profiles]]` have.
    KeysAndProfiles,
    /// `[keys]` and `[menus]` have.
    KeysAndMenus,
    /// `[[profiles]]` and `[menus]` have.
    ProfilesAndMenus,
    /// All three have.
    All,
}

/// A lock's texts, each naming the table(s) in error.
struct Texts {
    /// How a note on an undone change starts.
    cause: &'static str,
    /// The line above a read-only page's rows.
    read_only: &'static str,
    /// The note on a row whose change a reload undid.
    undone: &'static str,
}

/// The texts for one table in error, `$t` as the file spells it.
macro_rules! one {
    ($t:literal) => {
        Texts {
            cause: concat!("config.toml now has an error in ", $t),
            read_only: concat!(
                $t,
                " has an error in config.toml. Fix it there; this page is read-only until then."
            ),
            undone: concat!(
                "config.toml now has an error in ",
                $t,
                "; your change was undone."
            ),
        }
    };
}

/// The texts for the tables `$t` (a list, as a sentence names it) in error.
macro_rules! many {
    ($t:literal) => {
        Texts {
            cause: concat!($t, " have errors in config.toml"),
            read_only: concat!(
                $t,
                " have errors in config.toml. Fix them there; this page is read-only until then."
            ),
            undone: concat!($t, " have errors in config.toml; your change was undone."),
        }
    };
}

impl LockedBy {
    /// What `errors`, the file's last load's, lock; `None` while none of
    /// the tables has an error.
    pub(crate) fn of(errors: &[SettingsFileError]) -> Option<Self> {
        match (
            has_error_in(errors, "keys"),
            has_error_in(errors, "profiles"),
            has_error_in(errors, "menus"),
        ) {
            (false, false, false) => None,
            (true, false, false) => Some(Self::Keys),
            (false, true, false) => Some(Self::Profiles),
            (false, false, true) => Some(Self::Menus),
            (true, true, false) => Some(Self::KeysAndProfiles),
            (true, false, true) => Some(Self::KeysAndMenus),
            (false, true, true) => Some(Self::ProfilesAndMenus),
            (true, true, true) => Some(Self::All),
        }
    }

    /// The texts naming this lock's table(s).
    fn texts(self) -> Texts {
        match self {
            Self::Keys => one!("[keys]"),
            Self::Profiles => one!("[[profiles]]"),
            Self::Menus => one!("[menus]"),
            Self::KeysAndProfiles => many!("[keys] and [[profiles]]"),
            Self::KeysAndMenus => many!("[keys] and [menus]"),
            Self::ProfilesAndMenus => many!("[[profiles]] and [menus]"),
            Self::All => many!("[keys], [[profiles]] and [menus]"),
        }
    }

    /// The note on the profile `name` whose changes a reload with this
    /// error undid.
    pub(crate) fn profile_note(self, name: &str) -> String {
        format!(
            "{}; your changes to \"{name}\" were undone.",
            self.texts().cause
        )
    }

    /// The line above a read-only page's rows, naming the table(s) in
    /// error.
    pub(crate) fn read_only_line(self) -> &'static str {
        self.texts().read_only
    }

    /// The note on a row whose change a reload with this error undid.
    pub(crate) fn undone_note(self) -> &'static str {
        self.texts().undone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A load error at the top-level `key`.
    fn at(key: &str) -> SettingsFileError {
        SettingsFileError::from(&witty_config::ConfigError::Invalid {
            path: "config.toml".into(),
            line: 1,
            col: 1,
            key: Some(key.to_owned()),
            message: format!("{key} is broken"),
        })
    }

    #[test]
    fn each_table_in_error_locks_and_is_named() {
        assert_eq!(LockedBy::of(&[at("font")]), None);
        for (keys, lock, tables) in [
            (
                &["keys"][..],
                LockedBy::Keys,
                "config.toml now has an error in [keys]",
            ),
            (
                &["menus"][..],
                LockedBy::Menus,
                "config.toml now has an error in [menus]",
            ),
            (
                &["menus", "profiles"][..],
                LockedBy::ProfilesAndMenus,
                "[[profiles]] and [menus] have errors in config.toml",
            ),
            (
                &["menus", "font", "keys", "profiles"][..],
                LockedBy::All,
                "[keys], [[profiles]] and [menus] have errors in config.toml",
            ),
        ] {
            let errors: Vec<_> = keys.iter().map(|k| at(k)).collect();
            assert_eq!(LockedBy::of(&errors), Some(lock), "{keys:?}");
            assert_eq!(
                lock.profile_note("A"),
                format!("{tables}; your changes to \"A\" were undone."),
            );
            assert_eq!(
                lock.undone_note(),
                format!("{tables}; your change was undone.")
            );
        }
        assert_eq!(
            LockedBy::KeysAndMenus.read_only_line(),
            "[keys] and [menus] have errors in config.toml. Fix them there; this page is read-only until then."
        );
    }
}
