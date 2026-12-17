//! Whether an agent runs behind a terminal's shell: started with `&`, or stopped with Ctrl+Z.
//!
//! While the shell is in front its children are read, at once and then on every tick. A child is
//! sampled, with the members of its process group (`npx` leads the group of the agent it starts),
//! on [`LOOKS`] of those reads and not again: an agent may be recognisable only a moment after it
//! starts (see `foreground`), and a prompt's helper never is. So a shell at its prompt costs one
//! read of its children per tick. Once an agent is found it alone is looked up, until it is gone.
//!
//! The members of a group are found by reading every process of the system, the dearest
//! read here (its cost: ADR-0019). So the shells looked behind on one tick share one such read
//! ([`Groups`]), made only for a child that still has looks and is no agent itself.

use std::collections::HashMap;

use witty_core::{AgentEvent, ForegroundProcess, TerminalId};

use super::HostThread;
use super::foreground::Groups;
use super::terminal::Terminal;

/// How many looks a child of the shell gets to be recognised.
const LOOKS: u8 = 3;

/// What the host knows about the processes behind one terminal's shell.
#[derive(Default)]
pub(super) struct Background {
    /// The looks each child of the shell has had.
    looks: HashMap<u32, u8>,
    /// The agent found: its pid and start time, which together name one process.
    agent: Option<(u32, u64)>,
}

impl HostThread {
    /// A program took `terminal`'s foreground: what runs behind it is looked for again once the
    /// shell is back. The sink is told even though it knows of the program: it may hold an
    /// event sent before the program was reported.
    pub(super) fn clear_background(&mut self, terminal: TerminalId) {
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return;
        };
        if std::mem::take(&mut t.background).agent.is_some() {
            self.sink.event(AgentEvent::Background {
                terminal,
                running: false,
            });
        }
    }

    /// Every tick: looks behind every shell in front.
    pub(super) fn look_behind_shells(&mut self) {
        let shells: Vec<TerminalId> = self
            .terminals
            .iter()
            .filter(|(_, t)| t.shell_in_front().is_some())
            .map(|(id, _)| *id)
            .collect();
        let groups = Groups::new();
        for terminal in shells {
            self.look_behind_shell(terminal, &groups);
        }
    }

    /// Looks for an agent behind `terminal`'s shell, if that is in front, and tells the sink of a
    /// change. Shells looked behind at one time share `groups`.
    pub(super) fn look_behind_shell(&mut self, terminal: TerminalId, groups: &Groups) {
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return;
        };
        let Some(shell) = t.shell_in_front() else {
            return;
        };
        let mut background = std::mem::take(&mut t.background);
        let was_running = background.agent.is_some();
        if let Some((pid, start_ticks)) = background.agent
            && self
                .processes
                .foreground(pid)
                .is_none_or(|p| p.start_ticks != start_ticks)
        {
            background.agent = None;
            // Its pid may already be another child's.
            background.looks.remove(&pid);
        }
        if background.agent.is_none() {
            background.agent = self
                .find_behind(shell, &mut background.looks, groups)
                .map(|p| (p.pid, p.start_ticks));
        }
        let running = background.agent.is_some();
        if let Some(t) = self.terminals.get_mut(&terminal) {
            t.background = background;
        }
        if running != was_running {
            self.sink
                .event(AgentEvent::Background { terminal, running });
        }
    }

    /// The first agent among process `shell`'s children and their groups; `looks` counts the
    /// looks each child has had, and a child that had [`LOOKS`] is skipped.
    fn find_behind(
        &self,
        shell: u32,
        looks: &mut HashMap<u32, u8>,
        groups: &Groups,
    ) -> Option<ForegroundProcess> {
        let children = self.processes.children(shell);
        looks.retain(|pid, _| children.contains(pid));
        children.into_iter().find_map(|child| {
            let had = looks.entry(child).or_default();
            if *had == LOOKS {
                return None;
            }
            *had += 1;
            let p = self.sample(child)?;
            if self.recognised(&p, &self.identity_files(&p)) {
                return Some(p);
            }
            self.recognised_member(child, groups).map(|(p, _)| p)
        })
    }
}

impl Terminal {
    /// The terminal's shell, while it is in front.
    pub(super) fn shell_in_front(&self) -> Option<u32> {
        self.foreground_pid.filter(|_| self.foreground_shell)
    }
}
