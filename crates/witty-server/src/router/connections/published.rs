//! What was last sent to whom: the workspace list and the needs-you count
//! every window was given, the Overview last published, the subscribers that
//! asked for a fresh one, what the tray helper reported (the desktop, and a
//! hint held for the next window), what a restore at start has to tell the
//! first window, a crash protection notice and what the agent host said while
//! no window was open, and what starting terminals had to say while a window
//! attached or none was open.

use std::collections::{BTreeMap, VecDeque};

use witty_core::{WindowId, WorkspaceId};
use witty_protocol::{
    DesktopServicesView, MAX_WORKSPACES, OverviewView, ServerMsg, WireVec, WorkspaceSummary,
};

use super::connection::Subscription;
use super::{Connection, Connections, Shows};
use crate::client::ClientLink;

/// Each waiting lookup keeps a socket and a reader/session pair until the scan completes.
const MAX_PROFILE_LOOKUPS: usize = 32;
/// Most notices of the agent host that wait for a window.
const MAX_HELD_AGENTS: usize = 4;

#[derive(Default)]
pub(super) struct Published {
    /// Latest complete scan, also available while the next one runs.
    pub(super) installed: Option<Box<ServerMsg>>,
    /// One-shot requests only. They never enter the map of attached clients.
    profile_lookups: BTreeMap<WindowId, ClientLink>,
    /// The workspace list last given to every window.
    workspaces: WireVec<WorkspaceSummary, MAX_WORKSPACES>,
    /// The needs-you count last sent to the windows; `None` before the first.
    needs_you: Option<u32>,
    /// The Overview last published to subscribers.
    overview: Option<OverviewView>,
    /// Subscribers that asked for the Overview (they just attached or
    /// subscribed): the next publish sends them its view even when it equals
    /// the last one.
    fresh_overview: Vec<WindowId>,
    /// What the tray helper last reported about the desktop.
    desktop: DesktopServicesView,
    /// The window attaching now, if one is: it reads what starting its terminal has to say in its attach notice.
    attaching: Option<WindowId>,
    /// The newest notice that the shell fell back to another, held until a window attaches.
    held_fallback_shell: Option<String>,
    /// The newest notice that a terminal could not start, held for the window attaching then; if it did not take it
    /// and no other was open, until one attaches or a terminal starts.
    held_failed_start: Option<String>,
    /// The tray helper's hint, held until a window attaches.
    held_hint: Option<String>,
    /// What a restore has to say of terminals that could not start, held until a window attaches.
    held_unstarted: Option<String>,
    /// The notice that crash protection is off, held until a window attaches.
    held_crash_protection: Option<String>,
    /// What the agent host had to say while no window was open, held until one attaches: the last
    /// [`MAX_HELD_AGENTS`], oldest first.
    held_agents: VecDeque<String>,
    /// Witty mode as a window last set it; `None` until one has since the server started.
    witty_mode: Option<bool>,
}

impl Connections {
    /// Send only the profile list and close. A client that cannot wait for a scan
    /// (no worker, too many waiters or shutdown) can still resolve configured profiles.
    pub(in crate::router) fn lookup_profiles(&mut self, mut link: ClientLink, can_wait: bool) {
        if let Some(result) = self.published.installed.as_deref() {
            self.close(link.window, link, result.clone());
        } else if can_wait && self.published.profile_lookups.len() < MAX_PROFILE_LOOKUPS {
            // A lookup never launches anything. Don't hold a potentially large launch spec.
            link.launch = None;
            self.published.profile_lookups.insert(link.window, link);
        } else {
            self.close(
                link.window,
                link,
                ServerMsg::Installed {
                    agents: WireVec::default(),
                    shells: WireVec::default(),
                },
            );
        }
    }

    pub(in crate::router) fn forget_profile_lookup(&mut self, w: WindowId) {
        if let Some(link) = self.published.profile_lookups.remove(&w) {
            link.hangup.shutdown();
        }
    }

    pub(in crate::router) fn close_profile_lookups(&mut self) {
        for link in std::mem::take(&mut self.published.profile_lookups).into_values() {
            self.lookup_profiles(link, false);
        }
    }

    pub(in crate::router) fn invalidate_installed(&mut self) {
        self.published.installed = None;
    }

    pub(in crate::router) fn publish_installed(&mut self, result: Box<ServerMsg>) {
        self.send_where(&result, |_| true);
        self.published.installed = Some(result);
        self.close_profile_lookups();
    }

    /// Gives every window `list` when it differs from the one last sent.
    pub(in crate::router) fn publish_workspaces(
        &mut self,
        list: WireVec<WorkspaceSummary, MAX_WORKSPACES>,
    ) {
        if list == self.published.workspaces {
            return;
        }
        for (_, c) in self.iter().filter(|(_, c)| c.shows().is_some()) {
            c.link.out.workspaces(list.clone());
        }
        self.published.workspaces = list;
    }

    /// Whether the workspace list last published has these needs-you `counts` (a workspace left out
    /// has none).
    pub(in crate::router) fn lists_needs_you(&self, counts: &BTreeMap<WorkspaceId, u32>) -> bool {
        self.published.workspaces.iter().all(|w| {
            let count = counts.get(&w.id.into()).copied().unwrap_or_default();
            w.needs_you == count
        })
    }

    /// Gives window `w` the workspace list last published (a window that
    /// just attached gets it even when the list did not change).
    pub(in crate::router) fn give_workspaces(&self, w: WindowId) {
        if let Some(c) = self.get(w).filter(|c| c.shows().is_some()) {
            c.link.out.workspaces(self.published.workspaces.clone());
        }
    }

    /// Gives every window the needs-you `count` when it differs from the one
    /// last sent.
    pub(in crate::router) fn publish_needs_you(&mut self, count: u32) {
        if self.published.needs_you == Some(count) {
            return;
        }
        self.published.needs_you = Some(count);
        self.broadcast(&ServerMsg::NeedsYou { count });
    }

    /// Gives window `w` the needs-you `count` (one that just attached gets it
    /// even when it did not change).
    pub(in crate::router) fn give_needs_you(&mut self, w: WindowId, count: u32) {
        if self.published.needs_you == Some(count) {
            self.send(w, ServerMsg::NeedsYou { count });
        } else {
            self.published.needs_you = Some(count);
            self.broadcast(&ServerMsg::NeedsYou { count });
        }
    }

    /// Window `w` receives the messages between agents from now on, or no more.
    pub(in crate::router) fn subscribe_messages(&mut self, w: WindowId, on: bool) {
        if let Some(c) = self.get_mut(w) {
            c.messages = if on {
                Subscription::Fresh
            } else {
                Subscription::Off
            };
        }
    }

    /// The windows that receive the messages between agents: those to be sent everything now, which count as sent it,
    /// and those to be sent only what changed.
    pub(in crate::router) fn message_subscribers(&mut self) -> (Vec<WindowId>, Vec<WindowId>) {
        let (mut fresh, mut told) = (Vec::new(), Vec::new());
        for (w, c) in self.all.iter_mut().filter(|(_, c)| !c.overflowed) {
            match c.messages {
                Subscription::Off => {}
                Subscription::Fresh => {
                    c.messages = Subscription::On;
                    fresh.push(*w);
                }
                Subscription::On => told.push(*w),
            }
        }
        (fresh, told)
    }

    /// Subscriber `w` gets the Overview at the next publish, even if it did
    /// not change.
    pub(in crate::router) fn want_fresh_overview(&mut self, w: WindowId) {
        if !self.published.fresh_overview.contains(&w) {
            self.published.fresh_overview.push(w);
        }
    }

    /// Nobody receives the Overview: the next subscriber gets the next one
    /// built.
    pub(in crate::router) fn forget_overview(&mut self) {
        self.published.fresh_overview.clear();
        self.published.overview = None;
    }

    /// Sends `view` to every subscriber (windows whose Overview is open,
    /// then empty windows and tray helpers), unless it equals the last one
    /// sent; then only to subscribers that asked for a fresh view. One whose
    /// queue refuses it is marked overflowed.
    pub(in crate::router) fn publish_overview(&mut self, view: OverviewView) {
        let fresh = std::mem::take(&mut self.published.fresh_overview);
        let to: Vec<WindowId> = if self.published.overview.as_ref() == Some(&view) {
            fresh
                .into_iter()
                .filter(|w| self.get(*w).is_some_and(Connection::subscribed))
                .collect()
        } else {
            let windows = self
                .iter()
                .filter(|(_, c)| c.shows().is_some_and(Shows::subscribed));
            let observers = self.iter().filter(|(_, c)| c.shows().is_none());
            windows.chain(observers).map(|(w, _)| w).collect()
        };
        for w in to {
            self.send_with(w, |out| out.overview(view.clone()));
        }
        self.published.overview = Some(view);
    }

    /// What the tray helper last reported about the desktop.
    pub(in crate::router) fn desktop(&self) -> DesktopServicesView {
        self.published.desktop
    }

    /// The tray helper reported `desktop`.
    pub(in crate::router) fn set_desktop(&mut self, desktop: DesktopServicesView) {
        self.published.desktop = desktop;
    }

    /// A window set Witty mode to `on`: the server keeps it and tells every window (not the tray), the sender
    /// included, so windows that set it at once end on the last value the server saw.
    pub(in crate::router) fn publish_witty_mode(&mut self, on: bool) {
        self.published.witty_mode = Some(on);
        self.tell_windows(&ServerMsg::WittyMode { on });
    }

    /// Gives window `w` Witty mode when a window has set it since the server started.
    pub(in crate::router) fn give_witty_mode(&mut self, w: WindowId) {
        if let Some(on) = self.published.witty_mode {
            self.send(w, ServerMsg::WittyMode { on });
        }
    }

    /// Window `w` attaches from now until [`give_attach_notice`](Self::give_attach_notice).
    pub(in crate::router) fn begin_attach(&mut self, w: WindowId) {
        self.published.attaching = Some(w);
    }

    /// The shell could not start and a fallback shell did, as `text` says: every open window is told (see
    /// [`tell_all_but_attaching`](Self::tell_all_but_attaching)). It is held for the window attaching now or, with
    /// none open, for the first that attaches: the fallback shell stays in use, so no later start says it again.
    pub(in crate::router) fn tell_of_fallback_shell(&mut self, text: String) {
        self.tell_all_but_attaching(&text);
        // Asked after the sends: a window whose queue refused the notice no longer counts as open.
        if self.published.attaching.is_some() || self.last_focused_window().is_none() {
            self.published.held_fallback_shell = Some(text);
        }
    }

    /// A terminal could not start, as `text` says: every open window is told (see
    /// [`tell_all_but_attaching`](Self::tell_all_but_attaching)). It is held for the window attaching now only: with
    /// none open, a restore counts those it could not start ([`hold_unstarted`](Self::hold_unstarted)).
    pub(in crate::router) fn tell_of_failed_start(&mut self, text: String) {
        self.tell_all_but_attaching(&text);
        if self.published.attaching.is_some() {
            self.published.held_failed_start = Some(text);
        }
    }

    /// Tells every open window `text` at once, except the one attaching: its attach notice would replace it, so it
    /// reads `text` there.
    fn tell_all_but_attaching(&mut self, text: &str) {
        let attaching = self.published.attaching;
        self.send_where(&ServerMsg::notice(text), |c| {
            c.is_window() && Some(c.link.window) != attaching
        });
    }

    /// A terminal started: a failed start still held is no longer news, and the window that reads it next would take
    /// it for its own terminal's.
    pub(in crate::router) fn forget_failed_start(&mut self) {
        self.published.held_failed_start = None;
    }

    /// Drops what is held about starting terminals: the windows open were told, or the settings were reloaded, and
    /// with them the shells (if the new one cannot start either, its first start says so).
    pub(in crate::router) fn forget_starts(&mut self) {
        self.published.held_fallback_shell = None;
        self.published.held_failed_start = None;
    }

    /// Holds the tray helper's hint `text` for the next window that attaches.
    pub(in crate::router) fn hold_hint(&mut self, text: String) {
        self.published.held_hint = Some(text);
    }

    /// Holds `text`, on the terminals a restore could not start, for the first window that attaches.
    pub(in crate::router) fn hold_unstarted(&mut self, text: String) {
        self.published.held_unstarted = Some(text);
    }

    /// Holds `text`, the notice that crash protection is off, for the next window that attaches.
    pub(in crate::router) fn hold_crash_protection(&mut self, text: String) {
        self.published.held_crash_protection = Some(text);
    }

    /// The agent host says `text`: every window with a workspace is told, or the first that attaches if none is open. The
    /// host can finish a change that the server before it did not, as the server starts.
    pub(in crate::router) fn tell_of_agents(&mut self, text: String) {
        self.broadcast(&ServerMsg::notice(text.as_str()));
        // Asked after the sends: a window whose queue refused the notice no longer counts as open.
        if !self.has_windows() {
            let held = &mut self.published.held_agents;
            if held.len() == MAX_HELD_AGENTS {
                held.pop_front();
            }
            held.push_back(text);
        }
    }

    /// Window `w` (with a workspace or empty) attached, with `own` to say about that: it gets `own` and what is held
    /// for it (on a shell that fell back, a failed start, the terminals a restore could not start, the desktop hint,
    /// on crash protection, then what the agent host said). They are lines of one notice, since a window shows only its newest. Once the notice
    /// is queued, what was held is dropped. A window that is gone (closed with the workspace whose terminal could not
    /// start) or overflowed (its queue refused what it was sent on attach, or this notice) leaves what is held for the
    /// next, but for what the other windows open were told at once; `own` is not held.
    pub(in crate::router) fn give_attach_notice(&mut self, w: WindowId, own: Option<String>) {
        self.published.attaching = None;
        let p = &self.published;
        let held = p
            .held_fallback_shell
            .iter()
            .chain(&p.held_failed_start)
            .chain(&p.held_unstarted)
            .chain(&p.held_hint)
            .chain(&p.held_crash_protection)
            .chain(&p.held_agents);
        let lines: Vec<String> = own.into_iter().chain(held.cloned()).collect();
        if !lines.is_empty() {
            self.send(w, ServerMsg::notice(lines.join("\n")));
        }
        // Asked after the send: a window whose queue refused the notice no longer counts as open.
        if self.get(w).is_some() {
            self.published.held_unstarted = None;
            self.published.held_hint = None;
            self.published.held_crash_protection = None;
            self.published.held_agents.clear();
        }
        if self.last_focused_window().is_some() {
            self.forget_starts();
        }
    }
}
