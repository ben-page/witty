//! Every connection the router serves, in one map: windows with a workspace,
//! empty windows and the tray helper (see [`Role`]), with what each was last
//! sent and the sets derived from what each shows.
//!
//! A connection's derived sets (what its session streams, what counts as
//! shown, its preview only) are written only by
//! [`sync_visibility`](Connections::sync_visibility), from what it shows, its
//! preview and whether its Overview is open.
//!
//! A message a connection's queue refuses (it stopped reading and is over its
//! budget, or its session ended) marks it overflowed. Every lookup skips a
//! marked connection from then on, as if it had left; the router lets it go
//! (`Router::detach`) at one point per loop turn, after the message and before
//! the timers ([`take_overflowed`](Connections::take_overflowed)). One marked
//! after that point (by a timer, a poll or what a turn publishes last) is let
//! go by the next turn, which `Router::next` makes a timer turn at once: no
//! message is handled while a marked connection waits, so the model shows a
//! marked window only until the end of the turn that marked it. So no send
//! re-enters the router.

use std::collections::BTreeMap;
use std::thread;
use std::time::Duration;

use jetty_core::{TerminalId, WindowId, WorkspaceId};
use jetty_protocol::{ServerMsg, WindowModeView};

use super::exit::{SpawnThread, spawn_thread};
use crate::client::{ClientLink, Outbox};

mod connection;
#[cfg(test)]
mod overflow_tests;
mod published;
#[cfg(test)]
mod tests;

pub(super) use connection::{Connection, Role, Shows, VisibilityChange};
use published::Published;

/// Every connection, and what the router keeps about connections as a whole.
pub(super) struct Connections {
    all: BTreeMap<WindowId, Connection>,
    /// The marked connections not yet taken, in the order they were marked.
    overflowed: Vec<WindowId>,
    /// Sessions of connections told `WindowClosed` (or `HandedOff`); joined
    /// before the router returns so the message is written before the
    /// server exits.
    closing: Vec<thread::JoinHandle<()>>,
    /// A client has come (a refused one counts): until then the server waits
    /// for one rather than exit when it holds nothing (see `exit`).
    had_client: bool,
    /// Starts a closing window's watchdog (see [`close`](Self::close)).
    spawn_watchdog: SpawnThread,
    /// How long a closing window gets to read its last message.
    close_grace: Duration,
    /// What was last sent to whom, and what waits for a window.
    published: Published,
}

impl Connections {
    pub(super) fn new(close_grace: Duration) -> Self {
        Self {
            all: BTreeMap::new(),
            overflowed: Vec::new(),
            closing: Vec::new(),
            had_client: false,
            spawn_watchdog: spawn_thread,
            close_grace,
            published: Published::default(),
        }
    }

    /// Adds connection `w`. A client has come.
    pub(super) fn insert(&mut self, w: WindowId, c: Connection) {
        self.had_client = true;
        self.all.insert(w, c);
    }

    /// Connection `w`, unless it is marked overflowed.
    pub(super) fn get(&self, w: WindowId) -> Option<&Connection> {
        self.all.get(&w).filter(|c| !c.overflowed)
    }

    /// Connection `w`, unless it is marked overflowed.
    pub(super) fn get_mut(&mut self, w: WindowId) -> Option<&mut Connection> {
        self.all.get_mut(&w).filter(|c| !c.overflowed)
    }

    /// Connection `w`, marked overflowed or not: only for letting it go.
    pub(super) fn any(&self, w: WindowId) -> Option<&Connection> {
        self.all.get(&w)
    }

    /// Forgets connection `w`, marked overflowed or not: only for letting it
    /// go. The caller ends its connection.
    pub(super) fn remove(&mut self, w: WindowId) -> Option<Connection> {
        self.overflowed.retain(|o| *o != w);
        self.all.remove(&w)
    }

    /// Forgets window `w` (with a workspace), unless it is marked
    /// overflowed. The caller ends its connection.
    pub(super) fn take_window(&mut self, w: WindowId) -> Option<Connection> {
        self.shows(w)?;
        self.remove(w)
    }

    /// What window `w` shows, if it has a workspace and is not marked.
    pub(super) fn shows(&self, w: WindowId) -> Option<&Shows> {
        self.get(w)?.shows()
    }

    /// What window `w` shows, if it has a workspace and is not marked.
    pub(super) fn shows_mut(&mut self, w: WindowId) -> Option<&mut Shows> {
        match &mut self.get_mut(w)?.role {
            Role::Window(s) => Some(s),
            Role::EmptyWindow | Role::Tray => None,
        }
    }

    /// The workspace window `w` shows.
    pub(super) fn workspace_of(&self, w: WindowId) -> Option<WorkspaceId> {
        self.shows(w).map(|s| s.workspace)
    }

    /// The terminals of window `w`'s workspace; none for any other.
    pub(super) fn terms_of(&self, w: WindowId) -> Vec<TerminalId> {
        self.shows(w).map_or_default(|s| s.terms.clone())
    }

    /// Every connection not marked overflowed, by id.
    pub(super) fn iter(&self) -> impl Iterator<Item = (WindowId, &Connection)> {
        self.all
            .iter()
            .filter(|(_, c)| !c.overflowed)
            .map(|(w, c)| (*w, c))
    }

    /// Every window with a workspace not marked overflowed, by id.
    pub(super) fn windows(&self) -> impl Iterator<Item = (WindowId, &Shows)> {
        self.iter().filter_map(|(w, c)| c.shows().map(|s| (w, s)))
    }

    /// The ids of [`windows`](Self::windows).
    pub(super) fn window_ids(&self) -> Vec<WindowId> {
        self.windows().map(|(w, _)| w).collect()
    }

    /// The ids of every connection `pick` takes, marked overflowed or not:
    /// only for closing everything.
    pub(super) fn every_id(&self, pick: impl Fn(&Connection) -> bool) -> Vec<WindowId> {
        self.all
            .iter()
            .filter(|(_, c)| pick(c))
            .map(|(w, _)| *w)
            .collect()
    }

    /// Whether any window with a workspace is open.
    pub(super) fn has_windows(&self) -> bool {
        self.windows().next().is_some()
    }

    /// How many empty windows are open.
    pub(super) fn empty_windows(&self) -> usize {
        self.iter()
            .filter(|(_, c)| matches!(c.role, Role::EmptyWindow))
            .count()
    }

    /// Whether connection `w` is the tray helper.
    pub(super) fn is_tray(&self, w: WindowId) -> bool {
        self.get(w).is_some_and(|c| matches!(c.role, Role::Tray))
    }

    /// The window whose workspace holds terminal `t`.
    pub(super) fn holder_of(&self, t: TerminalId) -> Option<WindowId> {
        self.windows()
            .find(|(_, s)| s.terms.contains(&t))
            .map(|(w, _)| w)
    }

    /// Window `w` now shows `visible`. The caller syncs its visibility.
    pub(super) fn set_visible(&mut self, w: WindowId, visible: Vec<TerminalId>) {
        if let Some(s) = self.shows_mut(w) {
            s.set_visible(visible);
        }
    }

    /// Window `w` starts or stops receiving the Overview. The caller syncs
    /// its visibility.
    pub(super) fn set_subscribed(&mut self, w: WindowId, on: bool) {
        if let Some(s) = self.shows_mut(w) {
            s.set_subscribed(on);
        }
    }

    /// Connection `w` previews `term` (or nothing). The caller syncs its
    /// visibility.
    pub(super) fn set_preview(&mut self, w: WindowId, term: Option<TerminalId>) {
        if let Some(c) = self.get_mut(w) {
            c.set_preview(term);
        }
    }

    /// Empty window `w` becomes a window showing `ws`, with its Overview
    /// open; its prefs, preview, focus and link stay. False when `w` is not
    /// an empty window.
    pub(super) fn take_workspace(&mut self, w: WindowId, ws: WorkspaceId) -> bool {
        let Some(c) = self.get_mut(w) else {
            return false;
        };
        if !matches!(c.role, Role::EmptyWindow) {
            return false;
        }
        c.role = Role::Window(Shows::new(ws, true));
        true
    }

    /// Derives connection `w`'s sets from what it shows, its preview and
    /// whether its Overview is open; returns the old and the new, for the
    /// damage map and the status board. No change for a connection that is
    /// gone or marked.
    pub(super) fn sync_visibility(&mut self, w: WindowId) -> VisibilityChange {
        self.get_mut(w).map_or_default(Connection::sync_visibility)
    }

    /// Whether a connection other than `w` counts terminal `t` as shown.
    pub(super) fn shown_elsewhere(&self, w: WindowId) -> impl Fn(TerminalId) -> bool + '_ {
        move |t| self.iter().any(|(o, c)| o != w && c.shown().contains(&t))
    }

    /// Whether someone is looking at terminal `t`: a focused connection
    /// counts it as shown (a window shows it with its Overview closed, or
    /// previews it with it open; an empty window previews it).
    pub(super) fn looking(&self, t: TerminalId) -> bool {
        self.iter()
            .any(|(_, c)| c.focus.focused && c.shown().contains(&t))
    }

    /// The window (with a workspace or empty) that gained focus most
    /// recently; one that never reported focus counts as the oldest. `None`
    /// with no window open (the tray is not one).
    pub(super) fn last_focused_window(&self) -> Option<WindowId> {
        self.iter()
            .filter(|(_, c)| c.is_window())
            .map(|(w, c)| (c.focus.at, w))
            .max()
            .map(|(_, w)| w)
    }

    /// Whether any window (with a workspace or empty) is in single window
    /// mode, by the prefs it sent.
    pub(super) fn any_single_window(&self) -> bool {
        self.iter()
            .any(|(_, c)| c.is_window() && c.prefs.window_mode == WindowModeView::Single)
    }

    /// How a workspace reaches connection `w` when it asked for one that is
    /// detached: a window by its mode, an empty window in place (as in
    /// switcher mode, or single window mode when its prefs say so), the tray
    /// by opening a window (as in window mode).
    pub(super) fn delivery_mode(&self, w: WindowId) -> Option<WindowModeView> {
        let c = self.get(w)?;
        Some(match c.role {
            Role::Window(_) => c.prefs.window_mode,
            Role::EmptyWindow if c.prefs.window_mode == WindowModeView::Single => {
                WindowModeView::Single
            }
            Role::EmptyWindow => WindowModeView::Switcher,
            Role::Tray => WindowModeView::Window,
        })
    }

    /// Whether anyone receives the Overview.
    pub(super) fn has_subscribers(&self) -> bool {
        self.iter().any(|(_, c)| c.subscribed())
    }

    /// Queues `msg` for connection `w`; one whose queue refuses it is marked
    /// overflowed.
    pub(super) fn send(&mut self, w: WindowId, msg: ServerMsg) {
        self.send_with(w, |out| out.msg(msg));
    }

    /// Queues something for connection `w` with `queue`; one whose queue
    /// refuses it (`queue` returns false) is marked overflowed.
    pub(super) fn send_with(&mut self, w: WindowId, queue: impl FnOnce(&Outbox) -> bool) {
        if self.get(w).is_some_and(|c| !queue(&c.link.out)) {
            self.mark_overflowed(w);
        }
    }

    /// Tells every window's session that terminal `t` exited, so it
    /// forgets it. Costs nothing against the budgets, so none overflows.
    pub(super) fn forget_terminal(&self, t: TerminalId) {
        // A tray helper never streams a terminal: nothing to forget.
        for c in self.all.values().filter(|c| !matches!(c.role, Role::Tray)) {
            c.link.out.forget(t);
        }
    }

    /// Sends `msg` to every window with a workspace.
    pub(super) fn broadcast(&mut self, msg: &ServerMsg) {
        self.send_where(msg, |c| c.shows().is_some());
    }

    /// Sends `msg` to every empty window and tray helper.
    pub(super) fn tell_observers(&mut self, msg: &ServerMsg) {
        self.send_where(msg, |c| c.shows().is_none());
    }

    /// Sends `msg` to every tray helper.
    pub(super) fn tell_trays(&mut self, msg: &ServerMsg) {
        self.send_where(msg, |c| matches!(c.role, Role::Tray));
    }

    fn send_where(&mut self, msg: &ServerMsg, pick: impl Fn(&Connection) -> bool) {
        let full: Vec<WindowId> = self
            .iter()
            .filter(|(_, c)| pick(c) && !c.link.out.msg(msg.clone()))
            .map(|(w, _)| w)
            .collect();
        for w in full {
            self.mark_overflowed(w);
        }
    }

    /// Marks connection `w` overflowed: its queue refused a message. Every
    /// lookup skips it from now on.
    pub(super) fn mark_overflowed(&mut self, w: WindowId) {
        if let Some(c) = self.all.get_mut(&w)
            && !c.overflowed
        {
            c.overflowed = true;
            self.overflowed.push(w);
        }
    }

    /// The connections marked overflowed since the last call, in the order
    /// they were marked. They stay marked until the router lets them go.
    pub(super) fn take_overflowed(&mut self) -> Vec<WindowId> {
        std::mem::take(&mut self.overflowed)
    }

    /// Whether a connection is marked and not yet taken.
    pub(super) fn has_overflowed(&self) -> bool {
        !self.overflowed.is_empty()
    }

    /// Whether a client has come (a refused one counts).
    pub(super) fn had_client(&self) -> bool {
        self.had_client
    }

    /// Refuses a client that completed its handshake: it counts as come, and
    /// is told its window is closed.
    pub(super) fn refuse(&mut self, w: WindowId, link: ClientLink) {
        self.had_client = true;
        self.close(w, link, ServerMsg::WindowClosed);
    }

    /// Sends a client `last` (`WindowClosed`, or `HandedOff` to a launch
    /// whose request another window carried out) and lets its session end
    /// the connection.
    pub(super) fn close(&mut self, w: WindowId, link: ClientLink, last: ServerMsg) {
        let ClientLink {
            out,
            hangup,
            session,
            ..
        } = link;
        out.close(last);
        // A client that stopped reading would keep its session stuck in the
        // write: cut the connection after a grace period, or at once with no
        // watchdog, so the router's wait for the session stays bounded.
        let watched = hangup.clone();
        let grace = self.close_grace;
        let spawned = (self.spawn_watchdog)(
            format!("jetty-close-{}", w.get()),
            Box::new(move || {
                thread::sleep(grace);
                watched.shutdown();
            }),
        );
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not start close watchdog; cutting the connection now");
            hangup.shutdown();
        }
        self.closing.retain(|h| !h.is_finished());
        self.closing.push(session);
        tracing::info!(window = w.get(), "window closed");
    }

    /// The sessions of the connections closed so far, to wait for.
    pub(super) fn take_closing(&mut self) -> Vec<thread::JoinHandle<()>> {
        std::mem::take(&mut self.closing)
    }

    /// Starts each closing window's watchdog with `spawn` instead.
    #[cfg(test)]
    pub(super) fn set_spawn_watchdog(&mut self, spawn: SpawnThread) {
        self.spawn_watchdog = spawn;
    }
}
