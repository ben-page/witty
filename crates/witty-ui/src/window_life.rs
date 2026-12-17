//! The window's life: Quit and End Everything sent, nothing left to detach
//! from, and "Later" chosen on the older-protocol banner. Each changes only
//! through [`WindowLife`]'s methods.

/// Where the window is in its life.
#[derive(Default)]
pub(crate) struct WindowLife {
    /// Quit and End Everything was sent: the window closes once the
    /// connection is no longer ready.
    quitting: bool,
    /// The window has nothing to detach from (the server closed it, it was
    /// refused or had no workspace, or its `Detach` was sent): `on_exit`
    /// sends none.
    detached: bool,
    /// "Later" was chosen on the connected-on-an-older-protocol banner.
    restart_later: bool,
}

impl WindowLife {
    /// Quit and End Everything was sent.
    pub(crate) fn quit(&mut self) {
        self.quitting = true;
    }

    /// Whether Quit and End Everything was sent (and no reconnect came since).
    pub(crate) fn quitting(&self) -> bool {
        self.quitting
    }

    /// The window has nothing to detach from, or has sent its `Detach`.
    pub(crate) fn mark_detached(&mut self) {
        self.detached = true;
    }

    /// Marks the window detached; returns whether it was not yet, so the
    /// caller owes the server its one `Detach`.
    pub(crate) fn detach(&mut self) -> bool {
        !std::mem::replace(&mut self.detached, true)
    }

    /// Whether the window has nothing (more) to detach from.
    #[cfg(test)]
    pub(crate) fn detached(&self) -> bool {
        self.detached
    }

    /// "Later" on the older-protocol banner: it hides for the window's life.
    pub(crate) fn choose_later(&mut self) {
        self.restart_later = true;
    }

    /// Whether "Later" was chosen on the older-protocol banner.
    pub(crate) fn later_chosen(&self) -> bool {
        self.restart_later
    }

    /// A reconnect: the Quit was sent to the old server, which is gone.
    pub(crate) fn reconnect(&mut self) {
        self.quitting = false;
    }
}
