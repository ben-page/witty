//! The installed programs a platform can offer as terminal profiles.

use std::path::PathBuf;
use std::time::Instant;

/// An installed interactive shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundShell {
    /// Stable program name used to remember the profile, such as `nu`.
    pub name: &'static str,
    /// Name shown to the user, such as `Nushell`.
    pub display: &'static str,
    /// Absolute path by which the shell was found, preserving symlinks.
    pub path: PathBuf,
}

/// One scan of the user's installed programs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Interactive shells in profile order, excluding the default shell.
    pub shells: Vec<FoundShell>,
    /// Each requested program found, paired with its absolute path, in request order.
    pub commands: Vec<(String, PathBuf)>,
}

/// Looks up programs available to the user's terminals.
pub trait ProgramFinder: Send + Sync {
    /// Finds installed shells and looks up the program names in `commands` (the first words
    /// of launch commands). On a failed or timed-out environment query only the system shell
    /// list is used. Unreadable entries are skipped.
    ///
    /// Callable from any worker thread. Blocks on the filesystem and may run a shell until
    /// `deadline`. A filesystem call in progress can outlast the deadline.
    fn find(&self, commands: &[String], deadline: Instant) -> Found;

    /// As [`Self::find`], excluding the shell the server currently starts for
    /// `Shell` when it overrides the account default. Platforms without a
    /// configurable shell may use the default implementation.
    fn find_for_shell(
        &self,
        commands: &[String],
        deadline: Instant,
        _shell: Option<&str>,
    ) -> Found {
        self.find(commands, deadline)
    }
}
