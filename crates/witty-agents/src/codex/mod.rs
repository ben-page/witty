//! Codex CLI session recovery. The shared app server can own many threads from the same
//! working folder. Match the foreground CLI's title against its local thread index instead.

use std::path::{Path, PathBuf};

use witty_core::{
    AdapterId, AgentAdapter, AgentInput, AgentIntegration, AgentMessaging, AgentMonitor,
    AgentOutput, AgentSessionId, DetectContext, Detection, ForegroundProcess, MonitorContext,
};

mod follow;
mod hooks;
mod index;
mod interrupt;
mod messaging;
mod process;
pub(crate) mod reload;
mod rollout;

#[cfg(test)]
mod tests;

use follow::Follow;
use index::Index;
use process::local_cli;

const ADAPTER_ID: &str = "codex";
// Codex CLI 0.180.0 selects Kitty graphics by terminal name. Keep the
// hint inside the login shell so only the CLI and its children inherit it.
const GRAPHICS: &[&str] = &["/usr/bin/env", "TERM_PROGRAM=witty+kitty"];
const SESSION_INDEX: &str = "session_index.jsonl";
const SESSIONS: &str = "sessions";

/// The Codex CLI adapter. Only a local Codex process can start an index watch.
#[derive(Clone, Debug)]
pub struct CodexAdapter {
    hook_argv: Vec<String>,
    home: Option<PathBuf>,
    /// The folder that has Witty's runtime folder, if that is not where a program without variables looks.
    runtime_dir: Option<String>,
}

impl CodexAdapter {
    /// The server's Codex home. Without one, saved ids still resume.
    #[must_use]
    pub fn new(home: Option<PathBuf>) -> Self {
        Self {
            hook_argv: Vec::new(),
            home: home.and_then(|p| crate::paths::lexical(p.to_str()?)),
            runtime_dir: None,
        }
    }

    /// The folder that has Witty's runtime folder, `XDG_RUNTIME_DIR`, for a server whose folder is not the usual one.
    /// The entry for its MCP server names it then: Codex gives an MCP server none of its environment.
    #[must_use]
    pub fn with_runtime_dir(mut self, dir: Option<String>) -> Self {
        self.runtime_dir = dir;
        self
    }

    /// Enable global hook setup with the server's hook client argv before the
    /// adapter id. An empty command disables setup.
    #[must_use]
    pub fn with_hook_command(mut self, mut command: Vec<String>) -> Self {
        if !command.is_empty() {
            command.push(ADAPTER_ID.to_owned());
        }
        self.hook_argv = command;
        self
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

    fn icon(&self) -> Option<witty_core::AgentIcon> {
        // Prompt inside a hexagon.
        Some([
            [128, 0, 242, 64],
            [242, 64, 242, 191],
            [242, 191, 128, 255],
            [128, 255, 13, 191],
            [13, 191, 13, 64],
            [13, 64, 128, 0],
            [98, 79, 155, 128],
            [155, 128, 98, 177],
        ])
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

    fn integration(&self) -> Option<&dyn AgentIntegration> {
        Some(self)
    }

    fn hooks_are_shared(&self) -> bool {
        true
    }

    fn messaging(&self) -> Option<&dyn AgentMessaging> {
        Some(self)
    }

    fn launch_command(&self) -> Option<Vec<String>> {
        Some(vec!["codex".into()])
    }

    fn launch_prefix(&self, argv: &[String]) -> &'static [&'static str] {
        // Never let env interpret the executable as an option or assignment.
        if let Some((exe, args)) = argv.split_first()
            && !exe.starts_with('-')
            && !exe.contains('=')
            && process::interactive_cli(exe, args)
        {
            GRAPHICS
        } else {
            &[]
        }
    }

    fn resume_command(&self, session: &AgentSessionId) -> Option<Vec<String>> {
        uuid(session.as_str()).then(|| {
            GRAPHICS
                .iter()
                .copied()
                .chain(["codex", "resume", session.as_str()])
                .map(str::to_owned)
                .collect()
        })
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
    hooks: hooks::Hooks,
    /// A `SessionStart` established this id before a title matched it.
    hook_session: bool,
    /// The foreground process is a Codex CLI on this machine.
    local: bool,
}

impl Monitor {
    fn follow(&mut self, process: Option<&ForegroundProcess>) -> Vec<AgentOutput> {
        let mut out = Vec::new();
        if let Some(path) = self.watch.take() {
            out.push(AgentOutput::Unwatch { path });
        }
        self.name = None;
        self.hook_session = false;
        self.index = Index::default();
        self.resolve(&mut out);
        let cli = process.filter(|p| local_cli(p));
        self.local = cli.is_some();
        if let Some(p) = cli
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

    fn select(&mut self, id: AgentSessionId, name: Option<String>, out: &mut Vec<AgentOutput>) {
        self.session = Some(id.clone());
        out.push(AgentOutput::Session(id.clone()));
        if let Some(name) = name {
            out.push(AgentOutput::Title(name));
        }
        // A hook may identify the thread. Only a verified local process using
        // this home can set up the index watch and grant access to rollouts.
        if self.watch.is_some()
            && let Some(home) = &self.home
        {
            self.rollout.find(&home.join(SESSIONS), id, out);
        }
    }

    fn resolve(&mut self, out: &mut Vec<AgentOutput>) {
        let next = self
            .name
            .as_ref()
            .and_then(|name| self.index.unique(name).map(|id| (id, name)));
        if self.hook_session {
            let Some((id, name)) = &next else { return };
            self.hook_session = false;
            if Some(id) == self.session.as_ref() {
                out.push(AgentOutput::Title((*name).clone()));
                self.rollout.retry(false, out);
                return;
            }
        }
        // Each id has just one indexed name. On rename either the title or the
        // index changes first, losing the match until the other catches up.
        if next.as_ref().map(|(id, _)| id) == self.session.as_ref() {
            return;
        }
        let next = next.map(|(id, name)| (id, name.clone()));
        self.leave(out);
        if let Some((id, name)) = next {
            self.select(id, Some(name), out);
        } else {
            out.push(AgentOutput::SessionCleared);
            out.push(AgentOutput::Title(String::new()));
        }
    }

    /// Lets go of the session, if there is one, with what was shown of it.
    fn leave(&mut self, out: &mut Vec<AgentOutput>) {
        if self.session.take().is_some() {
            self.hooks = hooks::Hooks::default();
            self.rollout.stop(out);
            out.push(AgentOutput::ActivityReset);
        }
    }

    /// Another terminal has session `id` too. One of them is wrong unless both show it, so a hook's word is not enough.
    fn elsewhere(&mut self, id: &AgentSessionId) -> Vec<AgentOutput> {
        let mut out = Vec::new();
        if self.hook_session && self.session.as_ref() == Some(id) {
            self.hook_session = false;
            self.leave(&mut out);
            out.push(AgentOutput::SessionCleared);
            out.push(AgentOutput::Title(String::new()));
        }
        out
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
            AgentInput::Hook { json, own_process } => return self.on_hook(&json, own_process),
            AgentInput::SessionElsewhere(id) => return self.elsewhere(&id),
            AgentInput::Tick => {
                let mut out = self.hooks.tick(self.rollout.replaying());
                if !out.is_empty() {
                    self.rollout.replay(&mut out);
                }
                return out;
            }
            other => {
                let active = self.rollout.active();
                let replaying = self.rollout.replaying();
                let mut out = self.rollout.handle(other);
                for item in &mut out {
                    match item {
                        AgentOutput::ActivityReset => self.hooks = hooks::Hooks::default(),
                        AgentOutput::Activity(event) => self.hooks.completed(event),
                        _ => {}
                    }
                }
                // Resolve completions in this chunk before expiring any unmatched
                // starts. The file need not be accompanied by a Stop hook.
                if let Follow::Watching { parser, .. } = &mut self.rollout {
                    for turn in parser.ended_turns() {
                        self.hooks.file_end(turn);
                    }
                }
                if self.rollout.active() && !self.rollout.replaying() {
                    if replaying {
                        self.hooks.restore(&mut out);
                    } else if !active {
                        self.hooks.activate(&mut out);
                    }
                }
                return out;
            }
        }
        let mut out = Vec::new();
        self.resolve(&mut out);
        out
    }
}
