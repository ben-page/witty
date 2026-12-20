//! Codex CLI session recovery. The shared app server can own many threads from the same
//! working folder. Match the foreground CLI's title against its local thread index instead.

use std::path::{Path, PathBuf};

use witty_core::{
    AdapterId, AgentAdapter, AgentInput, AgentMonitor, AgentOutput, AgentSessionId, DetectContext,
    Detection, ForegroundProcess, MonitorContext,
};

mod follow;
mod index;
mod interrupt;
mod process;
mod rollout;

#[cfg(test)]
mod tests;

use follow::Follow;
use index::Index;
use process::local_cli;

const ADAPTER_ID: &str = "codex";
const SESSION_INDEX: &str = "session_index.jsonl";
const SESSIONS: &str = "sessions";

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
            home: home.and_then(|p| crate::paths::lexical(p.to_str()?)),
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
        AdapterId::new(ADAPTER_ID).expect("valid adapter id")
    }

    fn display_name(&self) -> String {
        "Codex".into()
    }

    fn detect(&self, cx: &DetectContext) -> Detection {
        if cx.profile_adapter.as_ref().map(AdapterId::as_str) == Some(ADAPTER_ID) {
            Detection::ByProfile
        } else if cx.foreground.as_ref().is_some_and(local_cli) {
            Detection::ByProcess
        } else if cx.hook_seen {
            Detection::ByHook
        } else if cx.status_app.as_deref() == Some(ADAPTER_ID) {
            Detection::ByStatusApp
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
            .flat_map(|home| [home.join(SESSION_INDEX), home.join(SESSIONS)])
            .filter_map(|p| p.into_os_string().into_string().ok())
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
    rollout: Follow,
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
            && let Some(path) = home.join(SESSION_INDEX).to_str()
        {
            self.watch = Some(path.to_owned());
            out.push(AgentOutput::Watch {
                path: path.to_owned(),
            });
        }
        out
    }

    fn resolve(&mut self, out: &mut Vec<AgentOutput>) {
        let next = self
            .name
            .as_ref()
            .and_then(|name| self.index.unique(name).map(|id| (id, name)));
        // Each id has just one indexed name. On rename either the title or the
        // index changes first, losing the match until the other catches up.
        if next.as_ref().map(|(id, _)| id) == self.session.as_ref() {
            return;
        }
        if self.session.take().is_some() {
            self.rollout.stop(out);
            out.push(AgentOutput::ActivityReset);
        }
        if let Some((id, name)) = next {
            self.session = Some(id.clone());
            out.push(AgentOutput::Session(id.clone()));
            out.push(AgentOutput::Title(name.clone()));
            if let Some(home) = &self.home {
                self.rollout.find(&home.join(SESSIONS), id, out);
            }
        } else {
            out.push(AgentOutput::SessionCleared);
            out.push(AgentOutput::Title(String::new()));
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
            other => return self.rollout.handle(other),
        }
        let mut out = Vec::new();
        self.resolve(&mut out);
        out
    }
}
