//! The systemd scope a start puts the keeper in, or the server when it starts without one, so that neither ends with
//! the unit of the window that started it. What they start inherits it, except the terminals' programs.

use std::io;
use std::process::{Child, Command};

#[cfg(target_os = "linux")]
use witty_platform::{ProcFs, ProcessScopes, ScopeLabel, SystemdScopes, spawn_placed};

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

/// The systemd unit this process runs in. The server logs it, because a start that could not place the server has no
/// log to say so in. `None` outside a unit, and on other platforms.
pub(crate) fn own_unit() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let cgroup = ProcFs::system().cgroup(std::process::id())?;
        unit_in(&cgroup).map(str::to_owned)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// The innermost service or scope on the path `cgroup`: a unit may have groups of its own below it.
#[cfg(target_os = "linux")]
fn unit_in(cgroup: &str) -> Option<&str> {
    cgroup.rsplit('/').find(|part| {
        [".service", ".scope"]
            .iter()
            .any(|kind| part.ends_with(kind))
    })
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::unit_in;

    #[test]
    fn the_unit_is_the_innermost_service_or_scope() {
        let manager = "/user.slice/user-1000.slice/user@1000.service";
        for (below, unit) in [
            ("", Some("user@1000.service")),
            ("/app.slice/a.scope", Some("a.scope")),
            ("/app.slice/a.service/worker", Some("a.service")),
        ] {
            assert_eq!(unit_in(&format!("{manager}{below}")), unit);
        }
        assert_eq!(unit_in("/user.slice"), None);
        assert_eq!(unit_in("/"), None);
    }
}
