//! Dropping a terminal that never started.

use super::{Effect, Model};
use crate::ids::TerminalId;
use crate::time::UnixSeconds;

impl Model {
    /// Ends terminal `t`, which never started (its spawn failed or was refused): removed from its layout, and its
    /// workspace retired if that was its last terminal, but never recorded in Recently closed and never killed (there
    /// is no process). `PersistRecentlyClosed` appears only when a retired workspace's scratch terminal was recorded.
    /// Unknown `t`: no effects.
    pub fn drop_unstarted(&mut self, t: TerminalId, now_unix: UnixSeconds) -> Vec<Effect> {
        checked!(self, {
            let mut fx = Vec::new();
            self.end_one(t, now_unix, false, false, &mut fx);
            if fx.contains(&Effect::PersistRecentlyClosed) && self.terminals.is_empty() {
                fx.push(Effect::ServerMayExit);
            }
            fx
        })
    }
}

#[cfg(test)]
mod tests;
