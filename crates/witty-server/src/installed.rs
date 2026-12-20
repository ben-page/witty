//! Discover launchable profiles off the router thread. Only one scan may be outstanding,
//! including the time its result spends waiting in the router inbox.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, bounded};
use witty_core::AgentAdapter;
use witty_platform::ProgramFinder;
use witty_protocol::{
    InstalledAgent, InstalledShell, ServerMsg, WireName, WirePath, WireText, WireVec,
};

use crate::router::RouterMsg;

const SCAN_LIMIT: Duration = Duration::from_secs(5);

/// The platform lookup and the commands offered by the registered adapters.
pub struct Discovery {
    finder: Box<dyn ProgramFinder>,
    candidates: Vec<InstalledAgent>,
}

impl Discovery {
    /// Take a snapshot of launch commands. The server looks them up at start and on each rescan.
    #[must_use]
    pub fn new(finder: Box<dyn ProgramFinder>, adapters: &[Arc<dyn AgentAdapter>]) -> Self {
        let candidates = adapters
            .iter()
            .filter_map(|adapter| {
                let args = adapter.launch_command()?;
                if args.first()?.is_empty() {
                    return None;
                }
                // Keep a command whole or omit the profile. Losing an argument changes its meaning.
                let command = args
                    .into_iter()
                    .map(WireText::try_new)
                    .collect::<Result<_, _>>()
                    .ok()?;
                Some(InstalledAgent {
                    id: WireText::try_new(adapter.id().as_str()).ok()?,
                    name: WireName::cut(adapter.display_name()),
                    command: WireVec::try_new(command).ok()?,
                })
            })
            .collect();
        Self { finder, candidates }
    }

    fn scan(&self, shell: Option<&str>) -> ServerMsg {
        let commands = self
            .candidates
            .iter()
            .map(|a| a.command[0].as_str().to_owned())
            .collect::<Vec<_>>();
        let found = self
            .finder
            .find_for_shell(&commands, Instant::now() + SCAN_LIMIT, shell);
        let mut agents: Vec<_> = self
            .candidates
            .iter()
            .filter(|agent| {
                found
                    .commands
                    .iter()
                    .any(|(name, _)| name == agent.command[0].as_str())
            })
            .cloned()
            .collect();
        agents.sort_by(|a, b| order(a).cmp(&order(b)));
        let shells = found
            .shells
            .into_iter()
            .filter_map(|shell| {
                Some(InstalledShell {
                    name: WireName::try_new(shell.name).ok()?,
                    display: WireName::cut(shell.display),
                    path: WirePath::new(shell.path.to_str()?)?,
                })
            })
            .collect();
        ServerMsg::Installed {
            agents: WireVec::cut(agents),
            shells: WireVec::cut(shells),
        }
    }

    /// Dropping the router closes the request channel. A scan in progress can finish
    /// without making shutdown wait for the login shell or a filesystem.
    pub(crate) fn start(self, tx: Sender<RouterMsg>) -> Option<Scanner> {
        let (request, work) = bounded::<Option<String>>(1);
        std::thread::Builder::new()
            .name("witty-installed".into())
            .spawn(move || {
                for shell in work {
                    let result = Box::new(self.scan(shell.as_deref()));
                    if tx.send(RouterMsg::Installed { shell, result }).is_err() {
                        break;
                    }
                }
            })
            .inspect_err(|error| tracing::warn!(%error, "could not start profile discovery"))
            .ok()?;
        Some(Scanner {
            request,
            running: false,
        })
    }
}

fn order(agent: &InstalledAgent) -> (u8, &str) {
    let id = agent.id.as_str();
    let rank = match id {
        witty_agents::CLAUDE_CODE_ID => 0,
        "codex" => 1,
        "antigravity" => 2,
        _ => 3,
    };
    (rank, id)
}

pub(crate) struct Scanner {
    request: Sender<Option<String>>,
    running: bool,
}

impl Scanner {
    pub(crate) fn rescan(&mut self, shell: Option<&str>) {
        if !self.running {
            self.running = self.request.try_send(shell.map(str::to_owned)).is_ok();
        }
    }

    pub(crate) fn finished(&mut self) {
        self.running = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_agents::{CodexAdapter, GenericAdapter};
    use witty_platform::Found;

    struct FakeFinder(&'static [&'static str]);

    impl ProgramFinder for FakeFinder {
        fn find(&self, commands: &[String], _: Instant) -> Found {
            Found {
                commands: commands
                    .iter()
                    .filter(|c| self.0.contains(&c.as_str()))
                    .map(|c| (c.clone(), format!("/bin/{c}").into()))
                    .collect(),
                shells: vec![],
            }
        }
    }

    fn agents(found: &'static [&'static str]) -> Vec<InstalledAgent> {
        let candidates = [
            ("zzz", "zzz"),
            ("aaa-other", "other"),
            ("claude-code", "claude"),
        ]
        .map(|(id, command)| InstalledAgent {
            id: WireText::cut(id),
            name: WireName::cut(id),
            command: [WireText::cut(command), WireText::cut("arg")].into(),
        });
        let mut discovery = Discovery::new(
            Box::new(FakeFinder(found)),
            &[
                Arc::new(CodexAdapter::new(None)),
                Arc::new(witty_agents::AntigravityAdapter::new(None, vec![])),
                Arc::new(GenericAdapter::new()),
            ],
        );
        discovery.candidates.extend(candidates);
        let ServerMsg::Installed { agents, .. } = discovery.scan(None) else {
            panic!("missing result")
        };
        agents.into_vec()
    }

    #[test]
    fn agents_in_the_fixed_order() {
        let found = agents(&["other", "codex", "agy", "zzz", "claude"]);
        assert_eq!(
            found.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["claude-code", "codex", "antigravity", "aaa-other", "zzz"]
        );
        assert_eq!(
            found[0].command.as_slice(),
            [WireText::cut("claude"), WireText::cut("arg")]
        );
    }

    #[test]
    fn a_request_during_a_scan_is_not_queued() {
        let (request, work) = bounded::<Option<String>>(1);
        let mut scanner = Scanner {
            request,
            running: false,
        };
        scanner.rescan(None);
        work.try_recv().expect("first scan requested");
        scanner.rescan(None);
        assert!(work.is_empty());
        scanner.finished();
        scanner.rescan(None);
        work.try_recv().expect("next scan requested");
    }

    #[test]
    fn an_agent_not_found_is_left_out() {
        let found = agents(&["codex"]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id.as_str(), "codex");
        assert_eq!(found[0].name.as_str(), "Codex");
        assert_eq!(found[0].command.as_slice(), [WireText::cut("codex")]);
    }
}
