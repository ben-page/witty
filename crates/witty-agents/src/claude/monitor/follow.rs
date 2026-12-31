//! Following a process: reading its pidfile, which names the session and its working folder.

use witty_core::{AgentOutput, ForegroundProcess};

use super::super::pidfile::{confirms, parse_pidfile};
use super::super::{is_claude_process, is_safe_session_id};
use super::ClaudeMonitor;
use super::paths::path_str;

/// Most bytes a pidfile read asks for: the file holds a pid, a session id and a few fields.
pub(super) const PIDFILE_MAX_BYTES: usize = 16 * 1024;

/// The process whose pidfile a monitor reads.
pub(super) struct Followed {
    pid: u32,
    start_ticks: u64,
    /// Its pidfile.
    path: String,
    /// Whether its name says it is a claude ([`is_claude_process`]): then a missing pidfile is
    /// one not written yet, and it is read again; any other process is dropped when it has none.
    named: bool,
}

impl ClaudeMonitor {
    /// Starts reading `p`'s pidfile. The process already followed changes nothing; one followed
    /// again after it was unfollowed is read again, and keeps the pidfile's edge (see
    /// `last_followed`): only a pidfile read for another process resets it, so a program in front
    /// between two runs of the same claude, with no pidfile of its own, leaves the edge alone.
    pub(super) fn follow(&mut self, p: &ForegroundProcess, out: &mut Vec<AgentOutput>) {
        if !self.reads_allowed() {
            self.unfollow();
            return;
        }
        if self
            .followed
            .as_ref()
            .is_some_and(|f| f.pid == p.pid && f.start_ticks == p.start_ticks)
        {
            return;
        }
        let file = self
            .paths
            .as_ref()
            .and_then(|paths| path_str(&paths.sessions.join(format!("{}.json", p.pid))));
        self.followed = file.map(|path| Followed {
            pid: p.pid,
            start_ticks: p.start_ticks,
            path,
            named: is_claude_process(p),
        });
        self.pidfile_pending = false;
        self.set_idle(false, out);
        self.request_pidfile(out);
    }

    pub(super) fn unfollow(&mut self) {
        self.followed = None;
        self.pidfile_pending = false;
    }

    pub(super) fn request_pidfile(&mut self, out: &mut Vec<AgentOutput>) {
        if let Some(f) = &self.followed
            && !self.pidfile_pending
        {
            self.pidfile_pending = true;
            out.push(AgentOutput::Read {
                path: f.path.clone(),
                max_bytes: PIDFILE_MAX_BYTES,
            });
        }
    }

    pub(super) fn is_pending_pidfile(&self, path: &str) -> bool {
        self.pidfile_pending && self.followed.as_ref().is_some_and(|f| f.path == path)
    }

    /// The followed process has no pidfile: a claude by name has not written it yet; any other
    /// process is not a claude, and is no longer read.
    pub(super) fn on_pidfile_missing(&mut self) {
        if self.followed.as_ref().is_some_and(|f| !f.named) {
            self.unfollow();
        }
    }

    pub(super) fn on_pidfile(&mut self, bytes: &[u8], out: &mut Vec<AgentOutput>) {
        let Some((pid, start, named)) = self
            .followed
            .as_ref()
            .map(|f| (f.pid, f.start_ticks, f.named))
        else {
            return;
        };
        // A process its name does not reveal needs the full proof: pid and start both match.
        if !named && !confirms(bytes, pid, start) {
            self.unfollow();
            return;
        }
        let Some(pf) = parse_pidfile(bytes, pid, start) else {
            return;
        };
        self.set_idle(pf.idle, out);
        // The pidfile is this process's: its edge resets only when it is another claude than the
        // one whose pidfile was read last.
        let replaced = self.last_followed.is_some_and(|l| l != (pid, start));
        if self.last_followed != Some((pid, start)) {
            self.pidfile_session = None;
            self.last_followed = Some((pid, start));
        }
        let Some(id) = pf.session_id.filter(|id| is_safe_session_id(id.as_str())) else {
            return;
        };
        let changed = self.pidfile_session.as_ref() != Some(&id);
        let search = if self.session.as_ref() == Some(&id) {
            if replaced {
                // The session was last named for the claude before this one: this one resumed it.
                out.push(AgentOutput::Session(id.clone()));
            }
            self.pidfile_session = Some(id);
            let idle = self.watched.is_none() && self.finding.is_none();
            if idle && self.retry_in > 0 {
                self.retry_in -= 1;
            }
            idle && self.retry_in == 0
        } else if changed {
            self.pidfile_session = Some(id.clone());
            self.switch_session(id, out);
            true
        } else {
            false
        };
        if pf.name.is_some() && pf.name != self.pid_name {
            self.pid_name = pf.name;
            self.update_title(out);
        }
        if search {
            self.cwd = pf.cwd.or(self.cwd.take());
            self.start_search(out);
        }
    }
}
