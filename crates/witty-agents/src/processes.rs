//! The agent host's foreground processes and the control socket's callers, read from the OS.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use witty_core::messaging::AgentProcess;
use witty_core::{ForegroundProcess, ProcessClock, ProcessLookup};

use crate::control::{Ancestor, Ancestors};

/// Most ancestors looked at, far more than shells and agents are nested.
const MAX_ANCESTORS: usize = 64;

/// [`ProcessLookup`] from the OS: `/proc`, through `witty_platform::ProcFs`. The composition root builds it and
/// passes it to [`AgentHost::start`](crate::AgentHost::start).
#[derive(Debug)]
pub struct SystemProcesses {
    proc: witty_platform::ProcFs,
}

impl Default for SystemProcesses {
    fn default() -> Self {
        Self {
            proc: witty_platform::ProcFs::system(),
        }
    }
}

impl ProcessLookup for SystemProcesses {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        self.proc.identity(pid).map(|p| ForegroundProcess {
            pid,
            name: p.name,
            argv: p.argv,
            start_ticks: p.start_ticks,
            exe: p.exe,
            env: Vec::new(),
            open_files: Vec::new(),
        })
    }

    fn groups(&self) -> HashMap<u32, Vec<u32>> {
        self.proc.groups()
    }

    fn children(&self, pid: u32) -> Vec<u32> {
        self.proc.children(pid)
    }

    fn open_files(&self, pid: u32, dirs: &[String]) -> Vec<String> {
        let dirs: Vec<_> = dirs.iter().map(PathBuf::from).collect();
        self.proc.open_files(pid, &dirs)
    }

    fn now(&self) -> Option<ProcessClock> {
        self.proc
            .moment()
            .map(|(boot, ticks)| ProcessClock { boot, ticks })
    }

    fn env_var(&self, pid: u32, name: &str) -> Option<String> {
        self.proc.env_var(pid, name)
    }
}

/// [`Ancestors`] from the OS: `/proc`, through `witty_platform::ProcFs`. The composition root builds it and passes it
/// to [`ControlListener::start`](crate::ControlListener::start).
#[must_use]
pub fn system_ancestors() -> Ancestors {
    let proc = witty_platform::ProcFs::system();
    Arc::new(move |pid| {
        ancestors_of(
            pid,
            |p| proc.parent(p),
            |p| {
                proc.identity(p).map(|found| Ancestor {
                    process: AgentProcess {
                        pid: p,
                        start_ticks: found.start_ticks,
                    },
                    name: found.name,
                })
            },
        )
    })
}

/// The ancestors of `pid`, nearest first, without process 1 and without `pid` itself. The walk ends where one cannot
/// be read, so none is ever skipped.
fn ancestors_of(
    pid: u32,
    parent: impl Fn(u32) -> Option<u32>,
    identify: impl Fn(u32) -> Option<Ancestor>,
) -> Vec<Ancestor> {
    let mut found: Vec<Ancestor> = Vec::new();
    let mut child = pid;
    for _ in 0..MAX_ANCESTORS {
        let Some(above) = parent(child).filter(|&p| p > 1) else {
            break;
        };
        if above == pid || found.iter().any(|a| a.process.pid == above) {
            break;
        }
        let ancestor = identify(above);
        // One that is still the parent was so all along, and its pid was not reused. Else it exited, and the
        // child has another one.
        if parent(child) != Some(above) {
            continue;
        }
        let Some(ancestor) = ancestor else {
            break;
        };
        found.push(ancestor);
        child = above;
    }
    found
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::process::{Command, Stdio};

    use super::*;

    fn named(pid: u32) -> Ancestor {
        Ancestor {
            process: AgentProcess {
                pid,
                start_ticks: u64::from(pid) * 10,
            },
            name: format!("p{pid}"),
        }
    }

    fn pids(found: &[Ancestor]) -> Vec<u32> {
        found.iter().map(|a| a.process.pid).collect()
    }

    #[test]
    fn ancestors_leave_out_the_process_itself_and_process_1() {
        let parent = |p| match p {
            50 => Some(40),
            40 => Some(30),
            30 => Some(1),
            1 => Some(0),
            _ => None,
        };
        assert_eq!(
            ancestors_of(50, parent, |p| Some(named(p))),
            [named(40), named(30)]
        );
        assert_eq!(ancestors_of(30, parent, |p| Some(named(p))), []);
        assert_eq!(
            ancestors_of(7, parent, |p| Some(named(p))),
            [],
            "it is gone"
        );
        // The kernel gives 0 for a process of another pid namespace.
        assert_eq!(ancestors_of(0, |_| Some(0), |p| Some(named(p))), []);
    }

    #[test]
    fn the_walk_ends_on_a_cycle_and_at_its_bound() {
        let cycle = |p| Some(if p == 50 { 40 } else { 50 });
        assert_eq!(pids(&ancestors_of(50, cycle, |p| Some(named(p)))), [40]);
        let endless = ancestors_of(10, |p| Some(p + 1), |p| Some(named(p)));
        assert_eq!(endless.len(), MAX_ANCESTORS);
    }

    /// Skipping an unreadable one could name an agent further out.
    #[test]
    fn the_walk_ends_at_an_ancestor_that_cannot_be_read() {
        let up = |p: u32| Some(p - 10);
        let hidden = |p| if p == 30 { None } else { Some(named(p)) };
        assert_eq!(pids(&ancestors_of(50, up, hidden)), [40]);
    }

    /// The shell 40 exits just after it was named as the parent: its child belongs to 20 by now, and pid 40 may
    /// already be another process.
    #[test]
    fn a_parent_that_exits_during_the_walk_is_not_taken() {
        let asked = Cell::new(0);
        let parent = |p| match p {
            50 => {
                asked.set(asked.get() + 1);
                Some(if asked.get() == 1 { 40 } else { 20 })
            }
            _ => Some(1),
        };
        assert_eq!(pids(&ancestors_of(50, parent, |p| Some(named(p)))), [20]);
    }

    #[test]
    fn a_childs_first_ancestor_is_this_process() {
        let mut child = Command::new("cat")
            .stdin(Stdio::piped())
            .spawn()
            .expect("cat");
        let found = system_ancestors()(child.id());
        drop(child.stdin.take());
        child.wait().unwrap();
        let me = witty_platform::proc_identity(std::process::id()).unwrap();
        assert_eq!(
            found.first(),
            Some(&Ancestor {
                process: AgentProcess {
                    pid: std::process::id(),
                    start_ticks: me.start_ticks,
                },
                name: me.name,
            })
        );
        assert!(found.iter().all(|a| a.process.pid > 1));
    }
}
