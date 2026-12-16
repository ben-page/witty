//! Crash protection being off (#442): no keeper keeps the terminals, so running programs end if this server crashes.

use jetty_protocol::{CrashProtectionOffView, ServerMsg};

use super::Router;

impl Router {
    /// Crash protection is off from now on, `why`: as the server starts without a keeper
    /// (`ServerConfig::crash_protection_off`), or when its keeper goes (`RouterMsg::KeeperLost`). Nothing when it is
    /// off already.
    ///
    /// It is a lasting state of this server, which every Overview carries, so a window that opens later sees it
    /// there. The windows open now, with a workspace or empty, are also told once with a notice; with none open, or
    /// when none took it, the next window that attaches is. The tray is never sent the notice. An upgrade's new
    /// server does not inherit the state: it has a link to the keeper of its own.
    ///
    /// A server that gets a keeper back would set the state to `None`, mark the Overview stale and drop the notice if
    /// it is still held: nothing else keeps it.
    pub(super) fn crash_protection_ends(&mut self, why: CrashProtectionOffView) {
        if self.crash_protection_off.is_some() {
            return;
        }
        self.crash_protection_off = Some(why);
        self.overview.mark_stale();
        let text = why.lines().join(" ");
        self.connections
            .tell_windows(&ServerMsg::notice(text.as_str()));
        // Asked after the sends: a window whose queue refused the notice no longer counts as open.
        if self.connections.last_focused_window().is_none() {
            self.connections.hold_crash_protection(text);
        }
    }
}

#[cfg(test)]
mod tests;
