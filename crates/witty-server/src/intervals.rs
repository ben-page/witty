//! The time limits the router decides with, in one place so a test sets the one it exercises instead of copying a
//! private constant.

use std::time::Duration;

/// Every interval the router, or a part it owns, waits on. [`Intervals::default`] in production.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intervals {
    /// How often every live terminal's output and foreground process are sampled for its status, and each
    /// attached client's terminals for busy flags and folder-derived tab titles.
    pub busy_poll: Duration,
    /// How long a tab dropped outside its window can be claimed by another window before it opens in a new one.
    pub drop_claim: Duration,
    /// How long a new tab waits for its repo's workspace lookup before it is placed in the window's workspace.
    pub placement_wait: Duration,
    /// How long a terminal start can take across all attempts. At boot
    /// also the interval after which new starts wait for later turns.
    pub start_wait: Duration,
    /// How long a re-run waits for the reopened shell's first prompt before it is dropped with a notice.
    pub rerun_prompt: Duration,
    /// After the first prompt, how long a re-run waits for the line editor to turn bracketed paste on before it
    /// types anyway. Too short for a line editor on a busy machine, and a multi-line command runs line by line; a
    /// shell that never turns it on waits this long.
    pub editor_fallback: Duration,
    /// How often a re-run that waits on its line editor looks at the terminal's paste mode (at most
    /// `editor_fallback`).
    pub editor_poll: Duration,
    /// A launched command that ends non-zero within this long of its start is reported as failing at once.
    pub quick_exit: Duration,
    /// How long a closing client gets to read its last message before the connection is cut.
    pub close_grace: Duration,
    /// The span over which a terminal's notifications are limited.
    pub notify_window: Duration,
    /// The span over which the tray helper's launches are counted.
    pub helper_window: Duration,
    /// The shortest time between two views of one window, or of the Overview, sent because terminal output
    /// changed them.
    pub view_pace: Duration,
    /// How long an upgrade waits for the new server at each stage, its `Hello` and the state part sent, then its
    /// `Ready` (ADR-0037): past it, the upgrade is abandoned and this server serves on (`TAKEOVER_STATE_WAIT`).
    pub takeover_wait: Duration,
    /// How long the windows get to read their `Relaunch` before the server hands over (`RELAUNCH_FLUSH`).
    pub relaunch_flush: Duration,
    /// After an upgrade that kept the layout, how long a plain attach waits, from the moment listening starts, for
    /// the relaunched windows to come back to the workspaces they showed (`REATTACH_WAIT`); past it, it opens as an
    /// Overview window.
    pub reattach_wait: Duration,
    /// How long a window waits for a Git read before it is told that Git took too long. Longer than the reader's own
    /// limit, so this only answers for a read stuck where the reader cannot check its clock.
    pub git_read: Duration,
}

/// How long an upgrade waits for the new server at each stage (see [`Intervals::takeover_wait`]).
pub const TAKEOVER_STATE_WAIT: Duration = Duration::from_secs(10);
/// How long the windows get to read their `Relaunch` (see [`Intervals::relaunch_flush`]).
pub const RELAUNCH_FLUSH: Duration = Duration::from_secs(2);
/// How long a plain attach waits for the relaunched windows after an upgrade (see [`Intervals::reattach_wait`]): a
/// relaunched window gives its relaunch up the client's `UPGRADING_WAIT` (also 30 s) after it handed it to its
/// worker, which is before this server listens, so past it every window has relaunched or given up.
pub const REATTACH_WAIT: Duration = Duration::from_secs(30);

impl Default for Intervals {
    fn default() -> Self {
        Self {
            busy_poll: Duration::from_millis(500),
            drop_claim: Duration::from_millis(300),
            placement_wait: Duration::from_millis(250),
            start_wait: Duration::from_secs(2),
            rerun_prompt: Duration::from_secs(5),
            editor_fallback: Duration::from_secs(2),
            editor_poll: Duration::from_millis(10),
            quick_exit: Duration::from_secs(2),
            close_grace: Duration::from_secs(2),
            notify_window: Duration::from_secs(10),
            helper_window: Duration::from_secs(600),
            view_pace: Duration::from_millis(16),
            takeover_wait: TAKEOVER_STATE_WAIT,
            relaunch_flush: RELAUNCH_FLUSH,
            reattach_wait: REATTACH_WAIT,
            git_read: Duration::from_secs(12),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One assertion per field, so changing a default is deliberate.
    #[test]
    fn the_default_intervals_are_todays_values() {
        let i = Intervals::default();
        assert_eq!(i.busy_poll, Duration::from_millis(500));
        assert_eq!(i.drop_claim, Duration::from_millis(300));
        assert_eq!(i.placement_wait, Duration::from_millis(250));
        assert_eq!(i.start_wait, Duration::from_secs(2));
        assert_eq!(i.rerun_prompt, Duration::from_secs(5));
        assert_eq!(i.editor_fallback, Duration::from_secs(2));
        assert_eq!(i.editor_poll, Duration::from_millis(10));
        assert_eq!(i.quick_exit, Duration::from_secs(2));
        assert_eq!(i.close_grace, Duration::from_secs(2));
        assert_eq!(i.notify_window, Duration::from_secs(10));
        assert_eq!(i.helper_window, Duration::from_secs(600));
        assert_eq!(i.view_pace, Duration::from_millis(16));
        assert_eq!(i.takeover_wait, Duration::from_secs(10));
        assert_eq!(i.relaunch_flush, Duration::from_secs(2));
        assert_eq!(i.reattach_wait, Duration::from_secs(30));
        assert_eq!(i.git_read, Duration::from_secs(12));
    }
}
