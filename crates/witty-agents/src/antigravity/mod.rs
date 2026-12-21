//! Local Antigravity CLI detection. OSC 7501 supplies titles directly to the router.
use std::path::{Path, PathBuf};
use witty_core::{
    AdapterId, AgentAdapter, AgentIntegration, AgentMonitor, AgentOutput, AgentSessionId,
    DetectContext, Detection, ForegroundProcess, MonitorContext,
};

mod activity;
mod hooks;
mod monitor;
mod settings;
#[cfg(test)]
mod tests;

/// Antigravity CLI (`agy`).
#[derive(Debug)]
pub struct AntigravityAdapter {
    home: Option<PathBuf>,
    hook_command: Vec<String>,
}

impl AntigravityAdapter {
    /// The Gemini base folder and Witty hook client command. An empty command disables setup.
    #[must_use]
    pub fn new(home: Option<PathBuf>, hook_command: Vec<String>) -> Self {
        Self {
            home: home.filter(|p| p.is_absolute()),
            hook_command,
        }
    }
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

// The host checks process identity across descriptor sampling and drops deleted files.
fn locks<'a>(p: &'a ForegroundProcess, dir: &'a Path) -> impl Iterator<Item = &'a str> {
    p.open_files.iter().filter_map(move |file| {
        let path = Path::new(file);
        if path.parent()? != dir {
            return None;
        }
        let id = path.file_name()?.to_str()?.strip_suffix(".lock")?;
        uuid(id).then_some(id)
    })
}

fn interactive(p: &ForegroundProcess) -> bool {
    !p.argv
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| {
            matches!(
                arg.split('=').next(),
                Some(
                    "-p" | "--print"
                        | "--prompt"
                        | "--hub"
                        | "--remote-agent"
                        | "--help"
                        | "--version"
                )
            )
        })
        && !p.argv.get(1).is_some_and(|arg| {
            matches!(
                arg.as_str(),
                "server"
                    | "acp"
                    | "agent"
                    | "agents"
                    | "changelog"
                    | "conversations"
                    | "help"
                    | "install"
                    | "login"
                    | "logout"
                    | "mcp"
                    | "mic-serve"
                    | "models"
                    | "plugin"
                    | "plugins"
                    | "remote-control"
                    | "update"
                    | "usage"
            )
        })
}

impl AntigravityAdapter {
    fn presence(&self) -> Option<PathBuf> {
        Some(self.home.as_ref()?.join("antigravity-cli/presence"))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Program {
    #[default]
    Unknown,
    Interactive,
    Excluded,
}

fn program(p: Option<&ForegroundProcess>, dir: Option<&Path>) -> Program {
    let Some(p) = p else {
        return Program::Unknown;
    };
    let named = p.name == "agy"
        || p.exe
            .as_deref()
            .and_then(|s| Path::new(s).file_name())
            .is_some_and(|n| n == "agy");
    if !named && dir.is_none_or(|dir| locks(p, dir).next().is_none()) {
        Program::Unknown
    } else if interactive(p) {
        Program::Interactive
    } else {
        Program::Excluded
    }
}

impl AgentAdapter for AntigravityAdapter {
    #[allow(clippy::expect_used, reason = "literal is a valid adapter id")]
    fn id(&self) -> AdapterId {
        AdapterId::new("antigravity").expect("valid adapter id")
    }
    fn display_name(&self) -> String {
        "Antigravity".into()
    }

    fn icon(&self) -> Option<witty_core::AgentIcon> {
        // Rising arch and a floating chevron.
        Some([
            [0, 220, 44, 183],
            [44, 183, 101, 47],
            [101, 47, 128, 26],
            [128, 26, 154, 47],
            [154, 47, 211, 183],
            [211, 183, 255, 220],
            [88, 223, 128, 180],
            [128, 180, 167, 223],
        ])
    }

    fn detect(&self, cx: &DetectContext) -> Detection {
        let mode = program(cx.foreground.as_ref(), self.presence().as_deref());
        if cx.profile_adapter.as_ref() == Some(&self.id()) {
            Detection::ByProfile
        } else if mode == Program::Excluded {
            Detection::No
        } else if mode == Program::Interactive {
            Detection::ByProcess
        } else if cx.hook_seen {
            Detection::ByHook
        } else if cx.status_app.as_deref() == Some(self.id().as_str()) {
            Detection::ByStatusApp
        } else {
            Detection::No
        }
    }
    fn file_roots(&self) -> Vec<String> {
        self.presence()
            .and_then(|p| p.into_os_string().into_string().ok())
            .into_iter()
            .collect()
    }
    fn open_file_dirs(&self) -> Vec<String> {
        self.file_roots()
    }
    fn monitor(&self, cx: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        monitor::Monitor::start(cx, self.presence())
    }
    fn integration(&self) -> Option<&dyn AgentIntegration> {
        Some(self)
    }
    fn launch_command(&self) -> Option<Vec<String>> {
        Some(vec!["agy".into()])
    }
    fn resume_command(&self, id: &AgentSessionId) -> Option<Vec<String>> {
        uuid(id.as_str()).then(|| vec!["agy".into(), "--conversation".into(), id.to_string()])
    }
}
