//! The Claude Code monitor: one terminal's state machine over pidfile, transcript and hooks.
//!
//! - The process in the foreground (detection by process, profile or hook, never by status app
//!   alone) has its pidfile read at once and again on every tick, while its name says it is a
//!   claude or its pidfile exists; a pidfile whose `procStart` is not the process's start is a
//!   reused pid's and ignored. The pidfile names the session; its transcript is `projects/<encoded cwd>/<id>.jsonl` when that folder lists it,
//!   else it is looked for in every `projects/*` folder, else it is watched in the encoded folder
//!   until it appears.
//! - A `SessionStart` hook names the session and its transcript. Every watched path must lie
//!   inside `<config_dir>/projects` after lexical normalisation, and session ids must be safe file
//!   stems; a monitor detected by status app alone never reads or watches anything.
//! - The watched transcript is the activity source. Bash hook events count only while no
//!   transcript is watched: the transcript has the times and the output.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use jetty_core::{
    ActivityEvent, ActivityKey, AgentInput, AgentMonitor, AgentOutput, AgentSessionId,
    CommandOutcome, Detection, ForegroundProcess, MonitorContext,
};

use super::hooks::{HookPayload, parse_hook};
use super::pidfile::{confirms, parse_pidfile};
use super::transcript::{TranscriptParser, exit_code};
use super::{encode_project_dir, is_claude_process, is_safe_session_id};
use crate::paths::lexical;

/// Most `projects/*` folders listed when looking for a transcript.
const MAX_SCAN_DIRS: usize = 1024;
/// Most bytes a pidfile read asks for: the file holds a pid, a session id and a few fields.
const PIDFILE_MAX_BYTES: usize = 16 * 1024;
/// Most bytes a folder listing read asks for (a project folder holds one transcript per session).
const LISTING_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Pidfile reads to wait before looking for an unfound transcript again (about 30 s).
const RETRY_READS: u32 = 15;

/// Claude's folders, as UTF-8 paths.
struct Paths {
    sessions: PathBuf,
    projects: PathBuf,
    projects_str: String,
}

impl Paths {
    fn new(config_dir: &Path) -> Option<Self> {
        let projects = lexical(config_dir.join("projects").to_str()?)?;
        Some(Self {
            sessions: config_dir.join("sessions"),
            projects_str: projects.to_str()?.to_owned(),
            projects,
        })
    }
}

/// Where the transcript search stands; each state waits for one listing.
enum Search {
    Idle,
    /// Listing the encoded-cwd folder.
    Encoded {
        dir: String,
    },
    /// Listing `projects/`.
    Projects,
    /// Listing the `projects/*` folders one at a time.
    Dirs {
        current: String,
        rest: VecDeque<String>,
    },
}

/// The process whose pidfile a monitor reads.
struct Followed {
    pid: u32,
    start_ticks: u64,
    /// Its pidfile.
    path: String,
    /// Whether its name says it is a claude ([`is_claude_process`]): then a missing pidfile is
    /// one not written yet, and it is read again; any other process is dropped when it has none.
    named: bool,
}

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
    session: Option<AgentSessionId>,
    cwd: Option<String>,
    search: Search,
    retry_in: u32,
    watched: Option<String>,
    parser: TranscriptParser,
    pid_name: Option<String>,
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
            session: None,
            cwd: cx.cwd,
            search: Search::Idle,
            retry_in: 0,
            watched: None,
            parser: TranscriptParser::new(),
            pid_name: None,
            transcript_name: None,
            title: None,
        };
        let mut out = Vec::new();
        if let Some(p) = &cx.foreground {
            m.follow(p, &mut out);
        }
        (m, out)
    }

    /// Whether this monitor may ask for pidfiles and listings: a status app alone is not enough
    /// (any program can print OSC 7501, even over ssh); a hook comes from a local process.
    fn reads_allowed(&self) -> bool {
        matches!(
            self.detection,
            Detection::ByProcess | Detection::ByProfile | Detection::ByHook
        ) && self.paths.is_some()
    }

    /// Starts reading `p`'s pidfile (the same process again changes nothing).
    fn follow(&mut self, p: &ForegroundProcess, out: &mut Vec<AgentOutput>) {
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
        self.pidfile_session = None;
        self.request_pidfile(out);
    }

    fn unfollow(&mut self) {
        self.followed = None;
        self.pidfile_pending = false;
    }

    fn request_pidfile(&mut self, out: &mut Vec<AgentOutput>) {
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

    fn is_pending_pidfile(&self, path: &str) -> bool {
        self.pidfile_pending && self.followed.as_ref().is_some_and(|f| f.path == path)
    }

    /// The followed process has no pidfile: a claude by name has not written it yet; any other
    /// process is not a claude, and is no longer read.
    fn on_pidfile_missing(&mut self) {
        if self.followed.as_ref().is_some_and(|f| !f.named) {
            self.unfollow();
        }
    }

    fn on_pidfile(&mut self, bytes: &[u8], out: &mut Vec<AgentOutput>) {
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
        let Some(id) = pf.session_id.filter(|id| is_safe_session_id(id.as_str())) else {
            return;
        };
        let changed = self.pidfile_session.as_ref() != Some(&id);
        let search = if self.session.as_ref() == Some(&id) {
            self.pidfile_session = Some(id);
            let idle = self.watched.is_none() && matches!(self.search, Search::Idle);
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
        self.search = Search::Idle;
        self.retry_in = 0;
        out.push(AgentOutput::Session(id.clone()));
        self.session = Some(id);
    }

    fn encoded_dir(&self) -> Option<String> {
        let enc = encode_project_dir(self.cwd.as_deref()?)?;
        path_str(&self.paths.as_ref()?.projects.join(enc))
    }

    fn start_search(&mut self, out: &mut Vec<AgentOutput>) {
        if !self.reads_allowed() || self.session.is_none() {
            return;
        }
        match self.encoded_dir() {
            Some(dir) => {
                out.push(AgentOutput::Read {
                    path: dir.clone(),
                    max_bytes: LISTING_MAX_BYTES,
                });
                self.search = Search::Encoded { dir };
            }
            None => self.scan_projects(out),
        }
    }

    fn scan_projects(&mut self, out: &mut Vec<AgentOutput>) {
        if let Some(paths) = &self.paths {
            out.push(AgentOutput::Read {
                path: paths.projects_str.clone(),
                max_bytes: LISTING_MAX_BYTES,
            });
            self.search = Search::Projects;
        }
    }

    /// The answer to a listing; `bytes` is `None` when the folder is missing.
    fn on_listing(&mut self, path: &str, bytes: Option<&[u8]>, out: &mut Vec<AgentOutput>) {
        let Some(file) = self.session.as_ref().map(|s| format!("{s}.jsonl")) else {
            return;
        };
        let lists = |dir: &str| {
            bytes
                .is_some_and(|b| entries(b).any(|n| n == file))
                .then(|| format!("{dir}/{file}"))
        };
        match std::mem::replace(&mut self.search, Search::Idle) {
            Search::Encoded { dir } if dir == path => match lists(&dir) {
                Some(t) => self.watch_transcript(&t, out),
                None => self.scan_projects(out),
            },
            Search::Projects if self.paths.as_ref().is_some_and(|p| p.projects_str == path) => {
                let encoded = self.cwd.as_deref().and_then(encode_project_dir);
                let rest = bytes.map_or_else(VecDeque::new, |b| {
                    entries(b)
                        .filter(|n| is_dir_name(n) && Some(*n) != encoded.as_deref())
                        .take(MAX_SCAN_DIRS)
                        .map(|n| format!("{path}/{n}"))
                        .collect()
                });
                self.next_dir(rest, out);
            }
            Search::Dirs { current, rest } if current == path => match lists(&current) {
                Some(t) => self.watch_transcript(&t, out),
                None => self.next_dir(rest, out),
            },
            other => self.search = other,
        }
    }

    fn next_dir(&mut self, mut rest: VecDeque<String>, out: &mut Vec<AgentOutput>) {
        if let Some(current) = rest.pop_front() {
            out.push(AgentOutput::Read {
                path: current.clone(),
                max_bytes: LISTING_MAX_BYTES,
            });
            self.search = Search::Dirs { current, rest };
            return;
        }
        // Found nowhere: a new session's transcript appears in the encoded folder.
        let target = self
            .encoded_dir()
            .zip(self.session.as_ref())
            .map(|(dir, id)| format!("{dir}/{id}.jsonl"));
        match target {
            Some(t) => self.watch_transcript(&t, out),
            None => self.retry_in = RETRY_READS,
        }
    }

    /// Watches `path` from its start. Every watch passes here: refused, and logged, unless reads
    /// are allowed and `path` lies inside the projects folder.
    fn watch_transcript(&mut self, path: &str, out: &mut Vec<AgentOutput>) {
        self.search = Search::Idle;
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

    fn on_appended(&mut self, bytes: &[u8], out: &mut Vec<AgentOutput>) {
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

    fn on_hook(&mut self, json: &[u8], out: &mut Vec<AgentOutput>) {
        let Some(h) = parse_hook(json) else {
            return;
        };
        match h.event.as_str() {
            "SessionStart" => self.on_session_start(h, out),
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => {
                if self.watched.is_none()
                    && let Some(ev) = hook_activity(h)
                {
                    out.push(AgentOutput::Activity(ev));
                }
            }
            _ => {}
        }
    }

    fn on_session_start(&mut self, h: HookPayload, out: &mut Vec<AgentOutput>) {
        let Some(id) = h
            .session_id
            .filter(|s| is_safe_session_id(s))
            .and_then(|s| AgentSessionId::new(&s).ok())
        else {
            return;
        };
        if self.session.as_ref() != Some(&id) {
            self.switch_session(id, out);
        }
        if let Some(path) = h.transcript_path {
            self.watch_transcript(&path, out);
        }
    }
}

impl AgentMonitor for ClaudeMonitor {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        let mut out = Vec::new();
        match input {
            AgentInput::Foreground(Some(p)) => self.follow(&p, &mut out),
            AgentInput::Foreground(None) => self.unfollow(),
            AgentInput::Tick => self.request_pidfile(&mut out),
            AgentInput::FileRead { path, bytes } => {
                if self.is_pending_pidfile(&path) {
                    self.pidfile_pending = false;
                    self.on_pidfile(&bytes, &mut out);
                } else {
                    self.on_listing(&path, Some(&bytes), &mut out);
                }
            }
            AgentInput::FileMissing { path } => {
                if self.is_pending_pidfile(&path) {
                    self.pidfile_pending = false;
                    self.on_pidfile_missing();
                } else {
                    self.on_listing(&path, None, &mut out);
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
            AgentInput::Hook { json } => self.on_hook(&json, &mut out),
            // The monitor asks for no Find yet.
            AgentInput::Found { .. } => {}
        }
        out
    }
}

/// A Bash tool hook as an activity event.
fn hook_activity(h: HookPayload) -> Option<ActivityEvent> {
    if h.tool_name.as_deref() != Some("Bash") {
        return None;
    }
    let key = ActivityKey::new(h.tool_use_id.as_deref()?).ok()?;
    Some(match h.event.as_str() {
        "PreToolUse" => ActivityEvent::CommandStarted {
            key,
            command: h.command.unwrap_or_default(),
            at_unix_ms: None,
        },
        "PostToolUse" => ActivityEvent::CommandFinished {
            key,
            outcome: CommandOutcome::Passed,
            output: String::new(),
            at_unix_ms: None,
        },
        _ => {
            let error = h.error.unwrap_or_default();
            ActivityEvent::CommandFinished {
                key,
                outcome: CommandOutcome::Failed {
                    exit: exit_code(&error),
                },
                output: error,
                at_unix_ms: None,
            }
        }
    })
}

/// The entry names in a directory listing (UTF-8 lines).
fn entries(bytes: &[u8]) -> impl Iterator<Item = &str> {
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|l| std::str::from_utf8(l).ok())
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// Whether a listing entry can name a `projects/*` folder.
fn is_dir_name(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', '\0'])
}

fn path_str(p: &Path) -> Option<String> {
    p.to_str().map(str::to_owned)
}

/// `path`, normalised, if it is an absolute `.jsonl` file strictly inside `projects`.
fn inside(projects: &Path, path: &str) -> Option<String> {
    let norm = lexical(path)?;
    let ok = norm.starts_with(projects)
        && norm != projects
        && norm.extension().is_some_and(|e| e == "jsonl");
    if ok { path_str(&norm) } else { None }
}

#[cfg(test)]
mod tests;
