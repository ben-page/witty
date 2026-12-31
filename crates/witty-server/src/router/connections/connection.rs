//! One connection: a window with a workspace, an empty window or the tray,
//! and the sets derived from what it shows.

use std::collections::HashMap;
use std::time::Instant;

use witty_core::{TerminalId, WorkspaceId};
use witty_protocol::{ClientPrefs, WindowModeView, WireName};

use crate::client::ClientLink;
use crate::helper::TrayKind;
use crate::view::StatusParts;

/// What the router knows about a connection.
pub(in crate::router) struct Connection {
    pub(in crate::router) link: ClientLink,
    pub(in crate::router) focus: Focus,
    /// The terminal its Overview previews, if any: a window only while its
    /// Overview is open, an empty window at any time, the tray never. Set
    /// through [`Connections::set_preview`](super::Connections::set_preview).
    preview: Option<TerminalId>,
    /// What the window said of its workspace preferences (`ClientMsg::SetPrefs`), `None` until it did; an empty
    /// window's are kept for when it shows a workspace. One that attached by a launch's handoff starts as having
    /// said single window mode, which the launch read from the settings (ADR-0031).
    prefs: Option<ClientPrefs>,
    pub(in crate::router) role: Role,
    /// This connection's window stayed on the old build after an unsuccessful handoff.
    pub(in crate::router) upgrade_aborted: bool,
    /// What [`Visibility::of`] last gave for its inputs: written only by
    /// [`Connections::sync_visibility`](super::Connections::sync_visibility).
    derived: Visibility,
    /// Whether it receives the messages between agents.
    pub(super) messages: Subscription,
    /// Its queue refused a message: every lookup skips it until the router
    /// lets it go (see `Connections`).
    pub(super) overflowed: bool,
}

/// Whether a window receives the messages between agents (`ClientMsg::SubscribeMessages`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Subscription {
    Off,
    /// It does, and was sent nothing since it asked.
    Fresh,
    On,
}

/// What a connection is.
pub(in crate::router) enum Role {
    /// A window with a workspace.
    Window(Shows),
    /// A window showing only the Overview until it picks a workspace.
    EmptyWindow,
    /// A tray helper (the server's own, or one started by hand, as `TrayKind` says): no window at all.
    Tray(TrayKind),
}

/// Whether a window has focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::router) struct Focus {
    /// It has focus now (`ClientMsg::WindowFocused`).
    pub(in crate::router) focused: bool,
    /// When it last gained focus.
    pub(in crate::router) at: Option<Instant>,
}

/// What a window with a workspace shows, and what it was last sent about it.
pub(in crate::router) struct Shows {
    pub(in crate::router) workspace: WorkspaceId,
    /// Every terminal in its workspace (commands are limited to these).
    pub(in crate::router) terms: Vec<TerminalId>,
    /// Terminals of the active tab, plus the scratch terminal while shown.
    /// Set through [`Connections::set_visible`](super::Connections::set_visible).
    visible: Vec<TerminalId>,
    /// The window receives the Overview (`ClientMsg::SubscribeOverview`).
    /// Set through [`Connections::set_subscribed`](super::Connections::set_subscribed).
    subscribed: bool,
    /// Last `ForegroundBusy` sent per terminal.
    pub(in crate::router) busy: HashMap<TerminalId, bool>,
    /// Titles and focused directories of the last workspace view sent.
    pub(in crate::router) titles: Vec<(WireName, Option<witty_protocol::WirePath>)>,
    /// Statuses of the last workspace view sent.
    pub(in crate::router) sent_status: StatusParts,
}

impl Shows {
    /// A window that shows `workspace` and has been sent nothing about it.
    pub(in crate::router) fn new(workspace: WorkspaceId, subscribed: bool) -> Self {
        Self {
            workspace,
            terms: Vec::new(),
            visible: Vec::new(),
            subscribed,
            busy: HashMap::new(),
            titles: Vec::new(),
            sent_status: StatusParts::default(),
        }
    }

    /// Terminals of the active tab, plus the scratch terminal while shown.
    pub(in crate::router) fn visible(&self) -> &[TerminalId] {
        &self.visible
    }

    /// Whether the window receives the Overview.
    pub(in crate::router) fn subscribed(&self) -> bool {
        self.subscribed
    }

    pub(super) fn set_visible(&mut self, visible: Vec<TerminalId>) {
        self.visible = visible;
    }

    pub(super) fn set_subscribed(&mut self, on: bool) {
        self.subscribed = on;
    }
}

impl Connection {
    /// A connection that just attached as `role`.
    pub(in crate::router) fn new(link: ClientLink, role: Role) -> Self {
        let prefs = link.handoff.then(|| ClientPrefs {
            window_mode: WindowModeView::Single,
            ..ClientPrefs::default()
        });
        Self {
            link,
            focus: Focus::default(),
            preview: None,
            prefs,
            role,
            upgrade_aborted: false,
            derived: Visibility::default(),
            messages: Subscription::Off,
            overflowed: false,
        }
    }

    /// Its workspace preferences: the default until it says them.
    pub(in crate::router) fn prefs(&self) -> ClientPrefs {
        self.prefs.clone().unwrap_or_default()
    }

    /// The window mode it said, `None` until it did.
    pub(super) fn said_mode(&self) -> Option<WindowModeView> {
        self.prefs.as_ref().map(|p| p.window_mode)
    }

    /// The window said its workspace preferences.
    pub(in crate::router) fn set_prefs(&mut self, p: ClientPrefs) {
        self.prefs = Some(p);
    }

    /// What it shows, when it is a window with a workspace.
    pub(in crate::router) fn shows(&self) -> Option<&Shows> {
        match &self.role {
            Role::Window(s) => Some(s),
            Role::EmptyWindow | Role::Tray(_) => None,
        }
    }

    /// Whether it is a window, with a workspace or empty (not the tray).
    pub(in crate::router) fn is_window(&self) -> bool {
        self.tray_kind().is_none()
    }

    /// Which tray it is, when it is a tray helper.
    pub(in crate::router) fn tray_kind(&self) -> Option<TrayKind> {
        match self.role {
            Role::Tray(kind) => Some(kind),
            Role::Window(_) | Role::EmptyWindow => None,
        }
    }

    /// Whether its queue refused a message (see `Connections`).
    pub(in crate::router) fn is_overflowed(&self) -> bool {
        self.overflowed
    }

    /// The terminal its Overview previews, if any.
    pub(in crate::router) fn preview(&self) -> Option<TerminalId> {
        self.preview
    }

    pub(super) fn set_preview(&mut self, term: Option<TerminalId>) {
        self.preview = term;
    }

    /// Whether it receives the Overview: a window while its Overview is
    /// open; an empty window and the tray always.
    pub(in crate::router) fn subscribed(&self) -> bool {
        self.shows().is_none_or(Shows::subscribed)
    }

    /// What its session streams (see [`streamed_set`]).
    pub(in crate::router) fn streamed(&self) -> &[TerminalId] {
        &self.derived.streamed
    }

    /// What counts as shown for statuses and looking (see [`shown_set`]).
    pub(in crate::router) fn shown(&self) -> &[TerminalId] {
        &self.derived.shown
    }

    /// The preview while the window does not also show it: its session does
    /// not consume its damage (see `crate::damage`).
    #[cfg(test)]
    pub(in crate::router) fn preview_only(&self) -> Option<TerminalId> {
        self.derived.preview_only
    }

    /// Derives its sets from its inputs again; returns the old and the new.
    pub(super) fn sync_visibility(&mut self) -> VisibilityChange {
        let visible = self.shows().map_or(&[][..], Shows::visible);
        let new = Visibility::of(visible, self.preview, self.subscribed());
        let old = std::mem::replace(&mut self.derived, new.clone());
        VisibilityChange { old, new }
    }
}

/// The sets a connection's visibility inputs (what it shows, its preview,
/// whether its Overview is open) give.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::router) struct Visibility {
    /// What its session streams.
    pub(in crate::router) streamed: Vec<TerminalId>,
    /// What counts as shown for statuses and looking.
    pub(in crate::router) shown: Vec<TerminalId>,
    /// The preview while not also shown.
    pub(in crate::router) preview_only: Option<TerminalId>,
}

impl Visibility {
    /// The sets of a connection that shows `visible`, previews `preview`, and
    /// receives the Overview when `subscribed`.
    pub(in crate::router) fn of(
        visible: &[TerminalId],
        preview: Option<TerminalId>,
        subscribed: bool,
    ) -> Self {
        let (streamed, preview_only) = streamed_set(visible, preview);
        Self {
            streamed,
            shown: shown_set(visible, preview, subscribed),
            preview_only,
        }
    }
}

/// A connection's sets before and after [`Connections::sync_visibility`](super::Connections::sync_visibility):
/// the router tells the status board and the damage map what changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::router) struct VisibilityChange {
    pub(in crate::router) old: Visibility,
    pub(in crate::router) new: Visibility,
}

impl VisibilityChange {
    /// Whether what the session streams changed.
    pub(in crate::router) fn restreams(&self) -> bool {
        self.old.streamed != self.new.streamed || self.old.preview_only != self.new.preview_only
    }
}

/// The terminals a window streams: those it shows (`visible`) and the one
/// its Overview previews, once each; and the preview when only previewed.
/// A preview of a terminal it shows is not streamed again.
pub(in crate::router) fn streamed_set(
    visible: &[TerminalId],
    preview: Option<TerminalId>,
) -> (Vec<TerminalId>, Option<TerminalId>) {
    let only = preview.filter(|p| !visible.contains(p));
    let mut streamed = visible.to_vec();
    streamed.extend(only);
    (streamed, only)
}

/// The terminals a window counts as shown (statuses and looking): those it
/// shows (`visible`), or while `subscribed` only the one its Overview
/// previews, since the Overview covers its panes (#128).
pub(in crate::router) fn shown_set(
    visible: &[TerminalId],
    preview: Option<TerminalId>,
    subscribed: bool,
) -> Vec<TerminalId> {
    if subscribed {
        preview.into_iter().collect()
    } else {
        streamed_set(visible, preview).0
    }
}
