//! Codex CLI session recovery. The shared app server can own many threads from the same
//! working folder. Match the foreground CLI's title against its local thread index instead.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use witty_core::{
    AdapterId, AgentAdapter, AgentInput, AgentMonitor, AgentOutput, AgentSessionId, DetectContext,
    Detection, ForegroundProcess, MonitorContext,
};

#[cfg(test)]
mod tests;

/// The Codex CLI adapter. Only a local Codex process can start an index watch.
#[derive(Debug)]
pub struct CodexAdapter {
    home: Option<PathBuf>,
}

impl CodexAdapter {
    /// The server's Codex home. Without one, saved ids still resume.
    #[must_use]
    pub fn new(home: Option<PathBuf>) -> Self {
        Self {
            home: home.filter(|p| p.is_absolute()),
        }
    }

    /// Uses the server's `CODEX_HOME`, defaulting to `$HOME/.codex`.
    #[must_use]
    pub fn from_env() -> Self {
        let dir = |key| {
            std::env::var_os(key)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        };
        Self::new(dir("CODEX_HOME").or_else(|| dir("HOME").map(|p| p.join(".codex"))))
    }
}

fn local_cli(p: &ForegroundProcess) -> bool {
    (p.name == "codex"
        || p.exe
            .as_deref()
            .and_then(|s| Path::new(s).file_name())
            .is_some_and(|n| n == "codex"))
        && !p
            .argv
            .iter()
            .any(|s| matches!(s.as_str(), "--remote" | "--cloud") || s.starts_with("--remote="))
        && !p
            .argv
            .get(1)
            .is_some_and(|s| matches!(s.as_str(), "exec" | "e" | "app-server" | "mcp-server"))
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(n, b)| match n {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

impl AgentAdapter for CodexAdapter {
    #[allow(clippy::expect_used, reason = "the literal is a valid adapter id")]
    fn id(&self) -> AdapterId {
        AdapterId::new("codex").expect("valid adapter id")
    }

    fn display_name(&self) -> String {
        "Codex".into()
    }

    fn detect(&self, cx: &DetectContext) -> Detection {
        if cx.foreground.as_ref().is_some_and(local_cli) {
            Detection::ByProcess
        } else if cx.profile_adapter.as_ref() == Some(&self.id()) {
            Detection::ByProfile
        } else {
            Detection::No
        }
    }

    fn process_env(&self) -> &'static [&'static str] {
        &["CODEX_HOME"]
    }

    fn file_roots(&self) -> Vec<String> {
        self.home
            .iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect()
    }

    fn monitor(&self, cx: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        let mut m = Monitor {
            home: self.home.clone().filter(|_| cx.detection.is_local()),
            ..Monitor::default()
        };
        let first = m.follow(cx.foreground.as_ref());
        (Box::new(m), first)
    }

    fn launch_command(&self) -> Option<Vec<String>> {
        Some(vec!["codex".into()])
    }

    fn resume_command(&self, session: &AgentSessionId) -> Option<Vec<String>> {
        uuid(session.as_str()).then(|| vec!["codex".into(), "resume".into(), session.to_string()])
    }
}

/// The default title has a thread name and project separated by a bar. Activity decorates
/// the name. A project alone, or a shortened name, cannot identify a thread.
fn thread_name(title: &str) -> Option<&str> {
    let title = title.strip_prefix("● ").unwrap_or(title);
    let title = title
        .strip_prefix("[ ! ] Action Required | ")
        .or_else(|| title.strip_prefix("[ . ] Action Required | "))
        .or_else(|| {
            title
                .strip_prefix(['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'])?
                .strip_prefix(' ')
        })
        .unwrap_or(title);
    let (name, project) = title.rsplit_once(" | ")?;
    (!project.is_empty() && !name.is_empty() && !name.ends_with("...")).then_some(name)
}

#[derive(Default)]
struct Monitor {
    home: Option<PathBuf>,
    watch: Option<String>,
    name: Option<String>,
    session: Option<AgentSessionId>,
    index: Index,
}

impl Monitor {
    fn follow(&mut self, process: Option<&ForegroundProcess>) -> Vec<AgentOutput> {
        let mut out = Vec::new();
        if let Some(path) = self.watch.take() {
            out.push(AgentOutput::Unwatch { path });
        }
        self.name = None;
        self.index = Index::default();
        self.resolve(&mut out);
        if let Some(p) = process.filter(|p| local_cli(p))
            && let Some(home) = &self.home
            && p.env_var("CODEX_HOME")
                .is_none_or(|v| v.is_empty() || Path::new(v) == home)
            && let Some(path) = home.join("session_index.jsonl").to_str()
        {
            self.watch = Some(path.to_owned());
            out.push(AgentOutput::Watch {
                path: path.to_owned(),
            });
        }
        out
    }

    fn resolve(&mut self, out: &mut Vec<AgentOutput>) {
        let next = self.name.as_deref().and_then(|n| self.index.unique(n));
        if next != self.session {
            self.session.clone_from(&next);
            out.push(next.map_or(AgentOutput::SessionCleared, AgentOutput::Session));
        }
    }
}

impl AgentMonitor for Monitor {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        match input {
            AgentInput::Foreground(p) => return self.follow(p.as_ref()),
            AgentInput::TerminalTitle(title) if self.watch.is_some() => {
                let name = thread_name(&title);
                if self.name.as_deref() == name {
                    return Vec::new();
                }
                self.name = name.map(str::to_owned);
            }
            AgentInput::FileAppended { path, bytes } if self.watch.as_ref() == Some(&path) => {
                self.index.append(&bytes);
            }
            AgentInput::FileReset { path } if self.watch.as_ref() == Some(&path) => {
                self.index = Index::default();
            }
            _ => return Vec::new(),
        }
        let mut out = Vec::new();
        self.resolve(&mut out);
        out
    }
}

/// The last complete record for each thread wins on rename. Bound each monitor's index
/// below a single host watch chunk. A partial index cannot establish uniqueness.
#[derive(Default)]
struct Index {
    bytes: usize,
    partial: Vec<u8>,
    names: HashMap<String, String>,
}

impl Index {
    fn append(&mut self, bytes: &[u8]) {
        self.bytes = self.bytes.saturating_add(bytes.len());
        if self.bytes > 4 * 1024 * 1024 {
            self.names.clear();
            self.partial.clear();
            return;
        }
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            self.partial.extend_from_slice(piece);
            if piece.ends_with(b"\n") {
                if let Ok(row) = serde_json::from_slice::<serde_json::Value>(&self.partial)
                    && let Some(id) = row["id"].as_str().filter(|id| uuid(id))
                    && let Some(name) = row["thread_name"].as_str()
                {
                    self.names.insert(id.to_owned(), name.to_owned());
                }
                self.partial.clear();
            }
        }
    }

    fn unique(&self, name: &str) -> Option<AgentSessionId> {
        let mut ids = self.names.iter().filter(|(_, n)| n.as_str() == name);
        let (id, _) = ids.next()?;
        if ids.next().is_some() {
            return None;
        }
        AgentSessionId::new(id).ok()
    }
}
