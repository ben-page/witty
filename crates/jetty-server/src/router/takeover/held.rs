//! What the older server holds while a handoff runs (see `takeover`): the windows' commands in arrival order, each
//! window's within its bounds, and the terminals' exits. After an abort they are applied, the exits first; on success
//! and on a stop the commands are dropped. After an upgrade, the new server holds the commands of the windows whose
//! attach waits for the relaunched windows the same way (see `reattach`).

use std::collections::{HashMap, VecDeque};

use jetty_core::{TerminalId, WindowId};
use jetty_protocol::{ClientMsg, MAX_PASTE};

use super::HELD_COMMANDS;
use crate::router::Moment;

/// What a handoff holds.
#[derive(Default)]
pub(in crate::router) struct Held {
    /// Every window's commands, in arrival order.
    commands: VecDeque<(WindowId, ClientMsg)>,
    /// What each window that sent a command holds.
    windows: HashMap<WindowId, WindowHold>,
    /// The terminals' exits, in arrival order, each with its code (`None`: a signal) and the turn's `now` it came in.
    exits: Vec<(TerminalId, Option<i32>, Moment)>,
}

/// What one window holds.
#[derive(Default)]
struct WindowHold {
    commands: usize,
    /// Bytes of `Text`, `Paste` and `PasteRaw`.
    text: usize,
    /// It sent past a bound: everything later of it is dropped (and the drop was logged once).
    full: bool,
}

impl Held {
    /// Whether window `w` holds a command.
    pub(in crate::router) fn holds_for(&self, w: WindowId) -> bool {
        self.windows.get(&w).is_some_and(|h| h.commands > 0)
    }

    /// Holds window `w`'s `msg` behind those it holds, unless it passes `HELD_COMMANDS` commands or `MAX_PASTE` bytes of
    /// text for `w`: then it and every later one of `w` are dropped, as before an upgrade held anything, and the drop
    /// is logged once for `w`. Dropping the rest, not only what does not fit, keeps a later command from running
    /// without one sent before it.
    pub(in crate::router) fn hold(&mut self, w: WindowId, msg: ClientMsg) {
        let text = text_len(&msg);
        let h = self.windows.entry(w).or_default();
        if h.full || h.commands >= HELD_COMMANDS || h.text.saturating_add(text) > MAX_PASTE {
            if !std::mem::replace(&mut h.full, true) {
                tracing::warn!(
                    window = w.get(),
                    held = h.commands,
                    "a window sent more during an upgrade than is held; the rest is dropped"
                );
            }
            return;
        }
        h.commands += 1;
        h.text += text;
        self.commands.push_back((w, msg));
    }

    /// Window `w` left: what it holds goes with it.
    pub(in crate::router) fn forget_window(&mut self, w: WindowId) {
        if self.windows.remove(&w).is_some() {
            self.commands.retain(|(x, _)| *x != w);
        }
    }

    /// Terminal `t` exited with `code` at `at`: applied once the handoff ends, as of `at`.
    pub(super) fn defer_exit(&mut self, t: TerminalId, code: Option<i32>, at: Moment) {
        self.exits.push((t, code, at));
    }

    /// Everything held, leaving nothing: the exits and the commands, each in arrival order.
    pub(in crate::router) fn take(&mut self) -> Taken {
        let Self {
            commands, exits, ..
        } = std::mem::take(self);
        Taken { commands, exits }
    }
}

/// What a handoff held, taken as it ends.
pub(in crate::router) struct Taken {
    pub(in crate::router) commands: VecDeque<(WindowId, ClientMsg)>,
    pub(super) exits: Vec<(TerminalId, Option<i32>, Moment)>,
}

/// The bytes of text `msg` carries toward a terminal: `Text`, `Paste` and `PasteRaw`; 0 for any other.
fn text_len(msg: &ClientMsg) -> usize {
    match msg {
        ClientMsg::Text { text, .. } => text.as_str().len(),
        ClientMsg::Paste { text, .. } | ClientMsg::PasteRaw { text, .. } => text.as_str().len(),
        _ => 0,
    }
}
