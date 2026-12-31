//! Which process of a terminal's foreground is its agent.
//!
//! The server reports the foreground process group's leader. An agent is often not the leader:
//! `npx` and `bunx` lead with the package runner, a wrapper script or `node` launcher may start
//! the agent as a child. So for a program (not the shell) in the foreground, every process of the
//! group is sampled (name, command line, executable, the variables and open files adapters name)
//! together with each adapter's identity file, and the first process an adapter recognises by
//! process becomes the terminal's foreground; with none, the leader stays.
//!
//! An agent can be recognisable only a moment after it starts (it writes its identity file at
//! start-up, a launcher `exec`s it later), so an unrecognised program is sampled again on polls
//! 1, 2, 4, 8 and 16 after the change (about 4 s), and after that its leader's identity is looked
//! up on every tick: a change (an `exec`) samples the group again.

use std::cell::OnceCell;
use std::collections::HashMap;

use witty_core::messaging::AgentProcess;
use witty_core::{AgentEvent, AgentInput, DetectContext, Detection, ForegroundProcess, TerminalId};

use super::HostThread;
use super::terminal::Terminal;
use crate::files::{confine, read_at};
use crate::guard::guarded;

/// Most bytes of an identity file read: Claude Code's session file is under 1 KiB.
const MAX_IDENTITY_FILE: usize = 64 * 1024;

/// The last poll (counted from the change) on which an unrecognised program is sampled again.
const LAST_RECHECK_POLL: u8 = 16;

/// Identity files as read: each one's path and contents.
type IdentityFiles = Vec<(String, Vec<u8>)>;

/// Every process group's members, read when first needed: one read takes milliseconds, so what
/// looks at several groups shares it.
pub(super) type Groups = OnceCell<HashMap<u32, Vec<u32>>>;

impl HostThread {
    /// Process `pid` with the environment variables and open files the adapters name.
    pub(super) fn sample(&self, pid: u32) -> Option<ForegroundProcess> {
        let mut p = self.processes.foreground(pid)?;
        p.env = self
            .adapters
            .iter()
            .flat_map(|a| guarded("process_env", || a.adapter.process_env()).unwrap_or_default())
            .filter_map(|name| {
                let value = self.processes.env_var(pid, name)?;
                Some(((*name).to_owned(), value))
            })
            .collect();
        p.open_files = if self.open_file_dirs.is_empty() {
            Vec::new()
        } else {
            self.processes.open_files(pid, &self.open_file_dirs)
        };
        // The pid could have been reused or the program replaced between reading its
        // identity and its descriptors. Never pair those files with an earlier program.
        if !p.open_files.is_empty()
            && !same_program(Some(&p), self.processes.foreground(pid).as_ref())
        {
            return None;
        }
        Some(p)
    }

    /// The identity files the adapters name for `p`, as read; unreadable ones, and ones outside
    /// their adapter's file roots (ADR-0019), are left out.
    pub(super) fn identity_files(&self, p: &ForegroundProcess) -> IdentityFiles {
        self.adapters
            .iter()
            .filter_map(|a| {
                let path = guarded("identity_file", || a.adapter.identity_file(p)).flatten()?;
                let open = confine(&a.roots, &path)?;
                match read_at(&open, &path, MAX_IDENTITY_FILE) {
                    AgentInput::FileRead { bytes, .. } => Some((path, bytes)),
                    _ => None,
                }
            })
            .collect()
    }

    /// Whether some adapter recognises `p` by process, given its identity files.
    pub(super) fn recognised(&self, p: &ForegroundProcess, files: &[(String, Vec<u8>)]) -> bool {
        let cx = by_process(p, files);
        self.adapters.iter().any(|a| recognises(a, &cx))
    }

    /// Tells the sink which process `terminal`'s agent is, if that changed; with `again`, also if it did not but is
    /// known. An agent that is not in front keeps its process for as long as that runs: it may be stopped.
    pub(super) fn report_process(&mut self, terminal: TerminalId, again: bool) {
        let Some(t) = self.terminals.get(&terminal) else {
            return;
        };
        let agent = t.agent.as_ref().map(|a| a.adapter);
        let in_front = agent.zip(t.foreground.as_ref()).filter(|(adapter, p)| {
            t.matched && recognises(&self.adapters[*adapter], &by_process(p, &t.identity_files))
        });
        let process = in_front
            .map(|(adapter, p)| {
                let (pid, start_ticks) = (p.pid, p.start_ticks);
                (adapter, AgentProcess { pid, start_ticks })
            })
            .or_else(|| {
                t.process.filter(|(adapter, p)| {
                    agent.is_none_or(|a| a == *adapter)
                        && self
                            .processes
                            .foreground(p.pid)
                            .is_some_and(|now| now.start_ticks == p.start_ticks)
                })
            });
        if process == t.process && !(again && process.is_some()) {
            return;
        }
        if let Some(t) = self.terminals.get_mut(&terminal) {
            t.process = process;
        }
        self.sink.event(AgentEvent::Process {
            terminal,
            process: process.map(|(_, p)| p),
        });
        self.report_restart(terminal);
    }

    /// Every tick: looks whether the agents that are not in front still run.
    pub(super) fn check_agents_aside(&mut self) {
        let aside: Vec<TerminalId> = self
            .terminals
            .iter()
            .filter(|(_, t)| t.agent_aside())
            .map(|(id, _)| *id)
            .collect();
        for terminal in aside {
            self.report_process(terminal, false);
        }
    }

    /// The first member of the process group `leader` leads, besides itself, that some adapter
    /// recognises by process, with its identity files; `groups` is read from the system if it was
    /// not yet.
    pub(super) fn recognised_member(
        &self,
        leader: u32,
        groups: &Groups,
    ) -> Option<(ForegroundProcess, IdentityFiles)> {
        let groups = groups.get_or_init(|| self.processes.groups());
        let members = groups.get(&leader).into_iter().flatten().copied();
        members.filter(|pid| *pid != leader).find_map(|pid| {
            let p = self.sample(pid)?;
            let files = self.identity_files(&p);
            self.recognised(&p, &files).then_some((p, files))
        })
    }

    /// Samples `terminal`'s foreground again and picks its agent process (see the module doc);
    /// returns whether the chosen process changed.
    pub(super) fn resolve_foreground(&mut self, terminal: TerminalId) -> bool {
        let Some(t) = self.terminals.get(&terminal) else {
            return false;
        };
        let (pgid, shell) = (t.foreground_pid, t.foreground_shell);
        let leader = pgid.and_then(|p| self.sample(p));
        let mut chosen = leader.clone();
        let mut files = leader
            .as_ref()
            .map_or_else(Vec::new, |p| self.identity_files(p));
        let mut matched = leader.as_ref().is_some_and(|p| self.recognised(p, &files));
        if let (Some(pgid), false, false) = (pgid, shell, matched)
            && let Some((p, f)) = self.recognised_member(pgid, &Groups::new())
        {
            (chosen, files, matched) = (Some(p), f, true);
        }
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return false;
        };
        let changed = t.foreground != chosen;
        t.leader = leader;
        t.foreground = chosen;
        t.identity_files = files;
        t.matched = matched;
        changed
    }

    /// Every poll: samples again the terminals whose program is in its recheck window (polls 1,
    /// 2, 4, 8 and 16 after the change) and not recognised yet.
    pub(super) fn recheck_foregrounds(&mut self) {
        let due: Vec<TerminalId> = self
            .terminals
            .iter_mut()
            .filter(|(_, t)| t.unrecognised_program())
            .filter_map(|(id, t)| {
                let poll = t.recheck_poll?;
                let next = poll.checked_add(1).filter(|n| *n <= LAST_RECHECK_POLL);
                t.recheck_poll = next;
                next.filter(|n| n.is_power_of_two()).map(|_| *id)
            })
            .collect();
        for terminal in due {
            if self.resolve_foreground(terminal) {
                self.detect(terminal, true);
            }
        }
    }

    /// An already recognised process can open, close or switch session files
    /// without changing foreground group. Only refresh adapters that requested sampling.
    pub(super) fn refresh_open_files(&mut self) {
        let active: Vec<_> = self
            .terminals
            .iter()
            .filter_map(|(&id, t)| t.tracks_open_files(&self.adapters).then_some(id))
            .collect();
        for terminal in active {
            if self.resolve_foreground(terminal) {
                self.detect(terminal, true);
            }
        }
    }

    /// Every tick: looks up again the leader of each terminal whose program is unrecognised and
    /// past its recheck window; a changed one (an `exec`) samples the group again and opens a
    /// new window.
    pub(super) fn watch_execs(&mut self) {
        let waiting: Vec<(TerminalId, u32)> = self
            .terminals
            .iter()
            .filter(|(_, t)| t.unrecognised_program() && t.recheck_poll.is_none())
            .filter_map(|(id, t)| Some((*id, t.foreground_pid?)))
            .collect();
        for (terminal, pid) in waiting {
            let now = self.processes.foreground(pid);
            let exec = self
                .terminals
                .get(&terminal)
                .is_some_and(|t| !same_program(t.leader.as_ref(), now.as_ref()));
            if !exec {
                continue;
            }
            if let Some(t) = self.terminals.get_mut(&terminal) {
                t.recheck_poll = Some(0);
            }
            if self.resolve_foreground(terminal) {
                self.detect(terminal, true);
            }
        }
    }
}

/// What an adapter detects by process: `p` alone, with its identity files.
fn by_process(p: &ForegroundProcess, files: &[(String, Vec<u8>)]) -> DetectContext {
    DetectContext {
        foreground: Some(p.clone()),
        identity_files: files.to_vec(),
        ..DetectContext::default()
    }
}

/// Whether `a` recognises the process of `cx` ([`by_process`]).
fn recognises(a: &super::Registered, cx: &DetectContext) -> bool {
    guarded("detect", || a.adapter.detect(cx)) == Some(Detection::ByProcess)
}

/// Whether `a` and `b` are the same program in the same process (the identity looked up again,
/// without the sampled environment or open files).
fn same_program(a: Option<&ForegroundProcess>, b: Option<&ForegroundProcess>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.pid == b.pid
                && a.start_ticks == b.start_ticks
                && a.name == b.name
                && a.argv == b.argv
                && a.exe == b.exe
        }
        (None, None) => true,
        _ => false,
    }
}

impl Terminal {
    /// Whether the agent whose process was reported is not in front: it is stopped, or gone.
    pub(super) fn agent_aside(&self) -> bool {
        self.process.is_some_and(|(_, p)| {
            self.foreground
                .as_ref()
                .is_none_or(|f| (f.pid, f.start_ticks) != (p.pid, p.start_ticks))
        })
    }

    /// A local foreground process whose session can change between two hooks.
    pub(super) fn tracks_open_files(&self, adapters: &[super::Registered]) -> bool {
        self.matched
            && !self.foreground_shell
            && self.agent.as_ref().is_some_and(|agent| {
                agent.detection.is_local() && !adapters[agent.adapter].open_dirs.is_empty()
            })
    }

    /// Whether a program (not the shell) has the foreground and no adapter recognises any of
    /// its group by process.
    pub(super) fn unrecognised_program(&self) -> bool {
        self.foreground_pid.is_some() && !self.foreground_shell && !self.matched
    }
}
