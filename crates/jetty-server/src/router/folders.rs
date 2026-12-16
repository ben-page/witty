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
//! | The shell moved on after its report | the old folder | the new one | where `L` leads, until the next report |
//! | A re-pointed link, the shell still where it led before | the link | the old folder | where `L` leads now |
//! | A shell with another root (`chroot`) | its path inside | the full path | where `L` leads here |
//! | A shell with other mounts (`unshare -m`) | reported, or the OS's text | none | where `L` leads here |
//! | The OS gives no path: a deleted folder, no permission, not UTF-8 | last known | none | where `L` leads |
//! | A saved or reopened folder, a profile's path | that path | none | where `L` leads |
//!
//! A terminal in a row with no `C` asks nothing when `L` is the folder last asked about: that question stands, so a
//! deleted folder is not asked about again. A prompt still refreshes it.

use jetty_core::{ContextFolder, TerminalId, WorkspaceId};
use jetty_term::ports::TerminalIo;

use super::Router;
use crate::view::terminal_cwd;

impl Router {
    /// The folder the OS reports for terminal `t`.
    pub(super) fn io_cwd(&self, t: TerminalId) -> Option<String> {
        self.terminals.cwd(t)
    }

    /// The folder known for terminal `t`: reported by its shell (OSC 7),
    /// else as the OS reports it now, else as last observed.
    pub(super) fn known_cwd(&self, t: TerminalId) -> Option<String> {
        terminal_cwd(t, &self.model, &|t| self.io_cwd(t))
    }

    /// The folder terminal `t` is in now, as a context request names it (see the module's table); `None` when none is
    /// known. Its logical path is [`known_cwd`](Self::known_cwd)'s. At most one read, and none for a reported folder
    /// with a program in front.
    pub(super) fn folder_of(&self, t: TerminalId) -> Option<ContextFolder> {
        let reported = self.model.terminal(t)?.cwd.is_reported();
        let io = self
            .terminals
            .get(t)
            .filter(|io| !reported || io.foreground_is_shell());
        let read = io.and_then(TerminalIo::cwd);
        let logical = terminal_cwd(t, &self.model, &|_| read.clone())?;
        Some(ContextFolder {
            logical,
            canonical: read.filter(|_| io.is_some_and(TerminalIo::cwd_is_canonical)),
        })
    }

    /// Looks at the folder terminal `t` is in (one read): records it in the model when the shell reports none, so
    /// titles, Recently closed records and reopening have it, and asks for its context when it is not the folder last
    /// asked about. Returns whether it asked.
    pub(super) fn follow_folder(&mut self, t: TerminalId) -> bool {
        let Some(folder) = self.folder_of(t) else {
            return false;
        };
        // Never replaces a reported folder.
        if self.model.observe_cwd(t, folder.logical.clone()) {
            self.layouts.changed(self.now.at);
        }
        self.context.locate(t, folder)
    }

    /// [Follows](Self::follow_folder) each of `ts` whose shell reports no folder: only the OS knows it moved. A shell
    /// that reports one is followed when it does.
    pub(super) fn observe_cwds(&mut self, ts: &[TerminalId]) {
        for &t in ts {
            if self.model.terminal(t).is_some_and(|i| !i.cwd.is_reported()) {
                self.follow_folder(t);
            }
        }
    }

    /// Like [`observe_cwds`](Self::observe_cwds) for `ws`'s scratch terminal,
    /// when every tab left passes `closing`: the close or move retires the
    /// workspace, which ends its scratch terminal too.
    pub(super) fn record_scratch_cwd_if_emptied(
        &mut self,
        ws: WorkspaceId,
        closing: impl Fn(&jetty_core::Tab) -> bool,
    ) {
        let scratch = self
            .model
            .workspace(ws)
            .filter(|wk| wk.tabs.iter().all(&closing))
            .and_then(|wk| wk.scratch)
            .map(|s| s.terminal);
        if let Some(s) = scratch {
            self.observe_cwds(&[s]);
        }
    }
}

#[cfg(test)]
mod tests;
