//! The Claude Code monitor: one terminal's state machine over pidfile, transcript and hooks.
//!
//! - The process in the foreground (detection by process, profile or hook, never by status app
//!   alone) has its pidfile read at once and again on every tick, while its name says it is a
//!   claude or its pidfile exists; a pidfile whose `procStart` is not the process's start is a
//!   reused pid's and ignored. The pidfile names the session; its transcript is found with one
//!   `Find` of `<id>.jsonl` in the `projects/*` folders: the encoded cwd's folder's when it holds
//!   one, else the first found, else it is watched in the encoded folder until it appears. Folders
//!   are never listed.
//! - Without a transcript a session has no conversation to resume. The monitor says so only once a
//!   `Find` that looked everywhere found none.
//! - A `SessionStart` hook names the session and its transcript. Every watched path must lie
//!   inside `<config_dir>/projects` after lexical normalisation, and session ids must be safe file
//!   stems; a monitor detected by status app alone never reads or watches anything.
//! - The watched transcript is the activity source. Bash hook events count only while no
//!   transcript is watched: the transcript has the times and the output.

use std::path::Path;

use witty_core::{
    AgentInput, AgentMonitor, AgentOutput, AgentSessionId, Detection, MonitorContext,
};

use super::transcript::TranscriptParser;
use follow::Followed;
use paths::{Paths, inside};

mod follow;
mod hook;
mod locate;
mod paths;

/// One terminal's Claude Code monitor.
pub(crate) struct ClaudeMonitor {
    /// `None` when the config folder is not UTF-8: no file feed, hooks only.
    paths: Option<Paths>,
    detection: Detection,
    /// The process whose pidfile is read.
    followed: Option<Followed>,
    pidfile_pending: bool,
    /// The id the pidfile gave last: it is acted on only when it changes, so a stale pidfile
    /// never undoes a newer session a hook reported.
    pidfile_session: Option<AgentSessionId>,
    /// The (pid, start ticks) whose pidfile was last read, kept when it is unfollowed and set
    /// only by a pidfile parsed for the followed process: the same process again keeps
    /// `pidfile_session`, so its stale pidfile still cannot undo a hook's newer session, even
    /// with another program (no pidfile) in front between; a pidfile for any other process (a
    /// reused pid has other start ticks) resets it.
    last_followed: Option<(u32, u64)>,
    session: Option<AgentSessionId>,
    cwd: Option<String>,
    /// The file name the pending `Find` asked for (`<id>.jsonl`); only its answer is acted on.
    finding: Option<String>,
    /// Unchanged pidfile reads left before an unfound transcript is looked for again.
    retry_in: u32,
    watched: Option<String>,
    /// Whether the session has a transcript, once a search or the transcript itself has told: a session has none until
    /// something is said in it, and cannot be resumed before. One that may be where the search did not look counts.
    has_transcript: Option<bool>,
    /// A hook named a transcript in a place where no `Find` looks.
    out_of_reach: bool,
    parser: TranscriptParser,
    pid_name: Option<String>,
    /// Whether the pidfile said last that the agent is idle.
    idle: bool,
    transcript_name: Option<String>,
    title: Option<String>,
}

impl ClaudeMonitor {
    /// Starts a monitor for the Claude Code install at `config_dir`.
    pub(crate) fn start(
        config_dir: &Path,
        cx: MonitorContext,
    ) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        let (m, out) = Self::new(config_dir, cx);
        (Box::new(m), out)
    }

    fn new(config_dir: &Path, cx: MonitorContext) -> (Self, Vec<AgentOutput>) {
        let mut m = Self {
            paths: Paths::new(config_dir),
            detection: cx.detection,
            followed: None,
            pidfile_pending: false,
            pidfile_session: None,
            last_followed: None,
            session: None,
            cwd: cx.cwd,
            finding: None,
            retry_in: 0,
            watched: None,
            has_transcript: None,
            out_of_reach: false,
            parser: TranscriptParser::new(),
            pid_name: None,
            idle: false,
            transcript_name: None,
            title: None,
        };
        let mut out = Vec::new();
        if let Some(p) = &cx.foreground {
            m.follow(p, &mut out);
        }
        (m, out)
    }

    /// Whether this monitor may ask for pidfiles and finds: a status app alone is not enough
    /// (any program can print OSC 7501, even over ssh); a hook comes from a local process.
    fn reads_allowed(&self) -> bool {
        self.detection.is_local() && self.paths.is_some()
    }

    /// A new agent session: reset the activity if there was one before, stop the old transcript.
    fn switch_session(&mut self, id: AgentSessionId, out: &mut Vec<AgentOutput>) {
        if self.session.is_some() {
            out.push(AgentOutput::ActivityReset);
        }
        if let Some(old) = self.watched.take() {
            out.push(AgentOutput::Unwatch { path: old });
        }
        self.parser = TranscriptParser::new();
        self.transcript_name = None;
        self.finding = None;
        self.retry_in = 0;
        self.has_transcript = None;
        self.out_of_reach = false;
        out.push(AgentOutput::Session(id.clone()));
        self.session = Some(id);
    }

    /// Watches `path` from its start. Every watch passes here: refused, and logged, unless reads
    /// are allowed and `path` lies inside the projects folder.
    fn watch_transcript(&mut self, path: &str, out: &mut Vec<AgentOutput>) {
        self.finding = None;
        if !self.reads_allowed() {
            return;
        }
        let Some(path) = self.paths.as_ref().and_then(|p| inside(&p.projects, path)) else {
            tracing::warn!(
                path = %path.escape_debug(),
                "ignoring a transcript path outside Claude's projects folder"
            );
            return;
        };
        if self.watched.as_deref() == Some(path.as_str()) {
            return;
        }
        if let Some(old) = self.watched.take() {
            out.push(AgentOutput::Unwatch { path: old });
        }
        self.parser = TranscriptParser::new();
        out.push(AgentOutput::Watch { path: path.clone() });
        self.watched = Some(path);
    }

    /// The session has a transcript, or has none yet; told when it is another answer than before. Untold, it has one.
    fn set_transcript(&mut self, exists: bool, out: &mut Vec<AgentOutput>) {
        let before = self.has_transcript.replace(exists).unwrap_or(true);
        if before != exists
            && let Some(session) = self.session.clone()
        {
            out.push(AgentOutput::Conversation { session, exists });
        }
    }

    fn on_appended(&mut self, bytes: &[u8], out: &mut Vec<AgentOutput>) {
        self.set_transcript(true, out);
        out.extend(
            self.parser
                .feed(bytes)
                .into_iter()
                .map(AgentOutput::Activity),
        );
        if self.parser.names() != self.transcript_name.as_deref() {
            self.transcript_name = self.parser.names().map(str::to_owned);
            self.update_title(out);
        }
    }

    fn set_idle(&mut self, idle: bool, out: &mut Vec<AgentOutput>) {
        if std::mem::replace(&mut self.idle, idle) != idle {
            out.push(AgentOutput::Idle(idle));
        }
    }

    /// Emits the title if it changed: the pidfile's name, else the transcript's.
    fn update_title(&mut self, out: &mut Vec<AgentOutput>) {
        let title = self.pid_name.as_ref().or(self.transcript_name.as_ref());
        if let Some(t) = title
            && self.title.as_ref() != Some(t)
        {
            self.title = Some(t.clone());
            out.push(AgentOutput::Title(t.clone()));
        }
    }
}

impl AgentMonitor for ClaudeMonitor {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        let mut out = Vec::new();
        match input {
            // A session is known here from this terminal's own process, so another's says nothing about it.
            AgentInput::TerminalTitle(_)
            | AgentInput::FoundNested { .. }
            | AgentInput::SessionElsewhere(_) => {}
            AgentInput::Foreground(Some(p)) => self.follow(&p, &mut out),
            AgentInput::Foreground(None) => self.unfollow(),
            AgentInput::Tick => {
                self.request_pidfile(&mut out);
                // One that a hook named, which gave nothing to read. Whether it is missing, a search tells.
                if self.watched.is_some()
                    && self.has_transcript.is_none()
                    && self.finding.is_none()
                    && !self.out_of_reach
                {
                    self.start_search(&mut out);
                }
            }
            // The pidfile is the only file read: any other answer is not this monitor's.
            AgentInput::FileRead { path, bytes } => {
                if self.is_pending_pidfile(&path) {
                    self.pidfile_pending = false;
                    self.on_pidfile(&bytes, &mut out);
                }
            }
            AgentInput::FileMissing { path } => {
                if self.is_pending_pidfile(&path) {
                    self.pidfile_pending = false;
                    self.on_pidfile_missing();
                }
            }
            AgentInput::FileAppended { path, bytes } => {
                if self.watched.as_deref() == Some(path.as_str()) {
                    self.on_appended(&bytes, &mut out);
                }
            }
            AgentInput::FileReset { path } => {
                if self.watched.as_deref() == Some(path.as_str()) {
                    self.parser = TranscriptParser::new();
                    out.push(AgentOutput::ActivityReset);
                }
            }
            AgentInput::Hook { json, .. } => self.on_hook(&json, &mut out),
            AgentInput::Found {
                root,
                file_name,
                paths,
                complete,
            } => self.on_found(&root, &file_name, (&paths, complete), &mut out),
        }
        out
    }
}

#[cfg(test)]
mod tests;
