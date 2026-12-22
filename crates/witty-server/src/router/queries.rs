//! Requests for text the terminal holds: a selection, the word or line around a position, a
//! search, the matches in a range, the link under a position.
//!
//! The router only checks that the window may reach the terminal and takes its state handle
//! (guarded, as every terminal call); it takes no terminal lock and compiles no pattern. It hands
//! the query to the asking window's session (`crate::session`), which runs it in steps
//! (`crate::query`) and answers every query exactly once, in the order the router handed them
//! over except for superseded spans and searches. A query the router refused (another window owns it, or
//! the call panicked) is handed over all the same and answered empty in its turn.
//!
//! A `Sync` takes the same road: handed to the session, which writes its `Synced` once every query
//! handed over before it is answered and every scroll and resize done (`Router::term_op`).

use std::collections::HashSet;
use witty_core::WindowId;
use witty_protocol::{Pos, TerminalId};

use super::Router;
use crate::query::{Ask, LinkContext, Query, host_is_remote};

impl Router {
    /// Hands `ask` of terminal `term` (`what`, for a panic's log) to window `w`'s session, with
    /// the terminal's state when `w`'s workspace holds it.
    pub(super) fn query(&mut self, w: WindowId, term: TerminalId, what: &'static str, ask: Ask) {
        let t = term.into();
        let state = self.guarded(w, t, what, |h| h.shared().clone());
        let q = Query::new(t, state, ask, self.selection_limit);
        self.hand_over(w, q);
    }

    /// Hands over the query for the link under `at`, with what the router knows to resolve it: the
    /// terminal's folder, whether its latest OSC 7 named another host, its foreground process, the
    /// home folder and this machine's host name.
    pub(super) fn link_at(&mut self, w: WindowId, term: TerminalId, request: u32, at: Pos) {
        let t = term.into();
        let context = LinkContext {
            known_cwd: self.known_cwd(t),
            remote_cwd: self.links.remote_cwd.contains(&t),
            foreground: self
                .guarded(w, t, "link at", |h| h.foreground_pid())
                .flatten(),
            home: self.links.home.clone(),
            local_host: self.links.local_host(),
        };
        let ask = Ask::Link {
            request,
            at,
            context,
        };
        self.query(w, term, "link at", ask);
    }

    /// Recheck ownership, visibility and the current process at the point of writing.
    pub(super) fn drop_paths(&mut self, w: WindowId, term: TerminalId, text: &str) {
        let t = term.into();
        let Some(connection) = self.connections.get(w) else {
            return;
        };
        let Some(shown) = connection.shows() else {
            return;
        };
        // A stack keeps streaming all its terminals, including its hidden members.
        // Overview and a switch between the drop and confirmation can hide the target.
        if connection.subscribed()
            || !shown.visible().contains(&t)
            || self
                .model
                .workspace(shown.workspace)
                .and_then(|ws| ws.tabs.get(ws.active_tab))
                .is_some_and(|tab| tab.hidden_member(t))
        {
            return;
        }
        let Some(front) = self.guarded(w, t, "drop paths", |h| h.foreground_pid()) else {
            return;
        };
        if self.links.remote_cwd.contains(&t)
            || front.is_some_and(witty_platform::process_is_elsewhere)
        {
            self.connections.send(
                w,
                witty_protocol::ServerMsg::notice(
                    "Files cannot be dropped into a remote terminal.",
                ),
            );
            return;
        }
        self.paste(w, term, text);
    }

    /// Records whether terminal `t`'s latest OSC 7 named another host (`host`, empty for none).
    pub(super) fn note_cwd_host(&mut self, t: witty_core::TerminalId, host: &str) {
        if host_is_remote(host, &self.links.local_host()) {
            self.links.remote_cwd.insert(t);
        } else {
            self.links.remote_cwd.remove(&t);
        }
    }

    /// Answers connection `w`'s `Sync { id }`, from any kind of window: everything the messages `w`
    /// sent before it caused is queued by now (one message a turn), and every view and the Overview
    /// waiting for its pacing interval are sent first (`paced_refresh`), so its session writes
    /// `Synced { id }` after those, once the queries and ops handed over before it are done
    /// (`Outbox::sync`). A connection over its backlog budget is marked overflowed (see `connections`).
    pub(super) fn sync(&mut self, w: WindowId, id: u64) {
        self.flush_all_views();
        if self.overview.hurry() {
            self.publish_overview();
        }
        self.connections.send_with(w, |out| out.sync(id));
    }

    /// Queues `q` for window `w`'s session; a window over its backlog budget is marked overflowed
    /// (see `connections`).
    fn hand_over(&mut self, w: WindowId, q: Query) {
        if self.connections.shows(w).is_some() {
            self.connections.send_with(w, |out| out.query(q));
        }
    }
}

/// What the router keeps to answer `LinkAt`.
pub(super) struct LinkLookup {
    /// Terminals whose latest OSC 7 named another host.
    remote_cwd: HashSet<witty_core::TerminalId>,
    /// The server's home folder, for `~/` paths.
    home: Option<String>,
    /// Reads this machine's host name, at each use: the machine may be renamed while the server runs.
    hostname: fn() -> Option<String>,
}

impl LinkLookup {
    pub(super) fn new(home: Option<String>) -> Self {
        Self::with_hostname(home, witty_platform::host_name)
    }

    /// Like [`new`](Self::new), with the host name read by `hostname`.
    fn with_hostname(home: Option<String>, hostname: fn() -> Option<String>) -> Self {
        Self {
            remote_cwd: HashSet::new(),
            home,
            hostname,
        }
    }

    /// This machine's host name, read now (`uname`, cheap); empty when unknown, so only an empty host or
    /// `localhost` is local.
    fn local_host(&self) -> String {
        (self.hostname)().unwrap_or_default()
    }

    /// A remote OSC 7 path cannot choose a local Git folder.
    pub(super) fn remote_folder(&self, t: witty_core::TerminalId) -> bool {
        self.remote_cwd.contains(&t)
    }

    /// Forgets terminal `t`, which has ended.
    pub(super) fn forget(&mut self, t: witty_core::TerminalId) {
        self.remote_cwd.remove(&t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_name_is_read_for_each_lookup() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn counting() -> Option<String> {
            let n = CALLS.fetch_add(1, Ordering::Relaxed);
            (n > 0).then(|| format!("box{n}"))
        }
        let lookup = LinkLookup::with_hostname(None, counting);
        assert_eq!(lookup.local_host(), "", "unknown: empty");
        assert_eq!(lookup.local_host(), "box1");
        assert_eq!(lookup.local_host(), "box2", "a renamed machine is seen");
    }
}
