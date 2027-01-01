//! The folder each terminal is in: read once per look, recorded in the model, and asked about when it is new.
//!
//! A folder has a logical path `L` and, when known, a canonical one `C` (every symlink resolved). `L` is the folder the
//! shell reports (OSC 7), else the one the OS gives, else the last one known. `C` is the OS's path, and is sent only
//! when it is this shell's folder as this process would find it: the OS gave one, its path is canonical here
//! ([`TerminalIo::cwd_is_canonical`]) and, when `L` was reported, the shell itself is in the foreground. The context
//! provider decides between the two: it looks at `C` first, so a dead mount is found by its own path, then looks up
//! where `L` leads now. `L` and `C` as the same text need no second look.
//!
//! | Case | `L` | `C` | Looked up |
//! |---|---|---|---|
//! | A shell that reports a plain folder | reported | the same text | `C` |
//! | It reports a symlinked folder (`~/nfs/p`) | reported | `/mnt/nfs/p` | where `L` leads, which is `C` |
//! | A shell that reports none | `C` | from the OS | `C` |
//! | It reports, and a program is in front: `ssh`, a nested shell | last local report | none | where `L` leads |
//! | A program reported a folder in front of a shell that reports none, and is gone | `C` | from the OS | `C` |
//! | The shell moved on after its report | the old folder | the new one | where `L` leads, until the next report |
//! | A re-pointed link, the shell still where it led before | the link | the old folder | where `L` leads now |
//! | A shell with another root (`chroot`) | its path inside | the full path | where `L` leads here |
//! | A shell with other mounts (`unshare -m`) | reported, or the OS's text | none | where `L` leads here |
//! | The OS gives no path: a deleted folder, no permission, not UTF-8 | last known | none | where `L` leads |
//! | A saved or reopened folder, a profile's path | that path | none | where `L` leads |
//!
//! A terminal in a row with no `C` asks nothing when `L` is the folder last asked about: that question stands, so a
//! deleted folder is not asked about again. A prompt still refreshes it.

use witty_core::{ContextFolder, Cwd, TerminalId, TerminalInfo};
use witty_term::ports::TerminalIo;

use super::Router;

impl Router {
    /// The folder the OS reports for terminal `t`.
    pub(super) fn io_cwd(&self, t: TerminalId) -> Option<String> {
        self.terminals.cwd(t)
    }

    /// Whether terminal `t`'s own shell is in front, asked now: [`shell_owns`](Self::shell_owns), one ioctl.
    pub(super) fn shell_in_front_now(&self, t: TerminalId) -> bool {
        let io = self.terminals.get(t);
        io.is_some_and(|h| self.shell_owns(t, h.foreground_pid(), h))
    }

    /// The folder recorded for terminal `t`. One that a program reported counts only while the program is in front of a
    /// shell that reports none, so this asks who is in front for such a folder, and for no other.
    fn recorded_cwd(&self, t: TerminalId) -> &Cwd {
        self.model.terminal(t).map_or(&Cwd::Unknown, |info| {
            if info.cwd_is_programs() && self.shell_in_front_now(t) {
                info.shell_cwd()
            } else {
                &info.cwd
            }
        })
    }

    /// Makes the model forget a folder that a program reported in terminal `t`, if the shell is in front again
    /// ([`recorded_cwd`](Self::recorded_cwd)).
    pub(super) fn drop_ended_programs_cwd(&mut self, t: TerminalId) {
        let programs = self
            .model
            .terminal(t)
            .is_some_and(TerminalInfo::cwd_is_programs);
        if programs && self.shell_in_front_now(t) && self.model.shell_is_back(t) {
            self.layouts.changed(self.now.at);
            self.overview.mark_stale_from_output();
        }
    }

    /// The folder known for terminal `t`: reported by its shell (OSC 7),
    /// else as the OS reports it now, else as last observed.
    pub(super) fn known_cwd(&self, t: TerminalId) -> Option<String> {
        self.recorded_cwd(t).current(|| self.io_cwd(t))
    }

    /// The folder terminal `t` is in now, as a context request names it (see the module's table); `None` when none is
    /// known. Its logical path is [`known_cwd`](Self::known_cwd)'s. At most one read, and none for a reported folder
    /// with a program in front.
    pub(super) fn folder_of(&self, t: TerminalId) -> Option<ContextFolder> {
        let cwd = self.recorded_cwd(t);
        let io = self
            .terminals
            .get(t)
            .filter(|io| !cwd.is_reported() || io.foreground_is_shell());
        let read = io.and_then(TerminalIo::cwd);
        let logical = cwd.current(|| read.clone())?;
        Some(ContextFolder {
            logical,
            canonical: read.filter(|_| io.is_some_and(TerminalIo::cwd_is_canonical)),
        })
    }

    /// Looks at the folder terminal `t` is in (one read): records it in the model when the shell reports none, so
    /// titles, Recently closed records and reopening have it, and asks for its context when it is not the folder last
    /// asked about. Returns whether it asked.
    pub(super) fn follow_folder(&mut self, t: TerminalId) -> bool {
        self.drop_ended_programs_cwd(t);
        let Some(folder) = self.folder_of(t) else {
            return false;
        };
        // Never replaces a reported folder.
        if self.model.observe_cwd(t, folder.logical.clone()) {
            self.layouts.changed(self.now.at);
            self.overview.mark_stale_from_output();
        }
        self.context.locate(t, folder)
    }

    /// [Follows](Self::follow_folder) each of `ts` whose shell reports no folder: only the OS knows it moved. A shell
    /// that reports one is followed when it does. Where a program in front has reported one, this only asks whether the
    /// program is still there.
    pub(super) fn observe_cwds(&mut self, ts: &[TerminalId]) {
        for &t in ts {
            self.drop_ended_programs_cwd(t);
            if self.model.terminal(t).is_some_and(|i| !i.cwd.is_reported()) {
                self.follow_folder(t);
            }
        }
    }
}

#[cfg(test)]
mod tests;
