//! The systemd scope a start puts the keeper in, or the server when it starts without one, so that neither ends with
//! the unit of the window that started it. What they start inherits it, except the terminals' programs.

use std::io;
use std::process::{Child, Command};

#[cfg(target_os = "linux")]
use witty_platform::{ProcessScopes, ScopeLabel, SystemdScopes, spawn_placed};

/// Starts the background processes of one start in a scope of their own, where there are scopes.
pub(crate) struct ServerScope {
    /// `None` where scopes are not used. Kept for the whole start, so that after a bus that does not answer a second
    /// process does not wait for it again.
    #[cfg(target_os = "linux")]
    scopes: Option<Box<dyn ProcessScopes>>,
}

impl ServerScope {
    /// Scopes where this process can ask for them
    /// ([`SystemdScopes::for_this_process`](witty_platform::SystemdScopes::for_this_process)).
    pub(crate) fn for_this_process() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            scopes: SystemdScopes::for_this_process()
                .map(|s| Box::new(s) as Box<dyn ProcessScopes>),
        }
    }

    /// `cmd.spawn()`, the program in a new scope. One that cannot be placed runs in this process's unit; finding that
    /// out takes at most [`PLACE_LIMIT`](witty_platform::PLACE_LIMIT).
    ///
    /// # Errors
    /// The program could not be started.
    pub(crate) fn spawn(&self, cmd: &mut Command) -> io::Result<Child> {
        #[cfg(target_os = "linux")]
        if let Some(scopes) = &self.scopes {
            return spawn_placed(cmd, scopes.as_ref(), ScopeLabel::Server, None);
        }
        cmd.spawn()
    }
}

#[cfg(all(test, target_os = "linux"))]
impl ServerScope {
    /// No scopes: every program runs in the test's own unit.
    pub(crate) fn none() -> Self {
        Self { scopes: None }
    }

    /// Scopes from `scopes`.
    pub(crate) fn from(scopes: impl ProcessScopes + 'static) -> Self {
        Self {
            scopes: Some(Box::new(scopes)),
        }
    }
}
