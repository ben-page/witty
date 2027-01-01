//! The Witty server's services, composed in one place: the git context host,
//! the agent host with its adapters, consent stores and hook socket, and the
//! shell integration folder.
//!
//! `witty-server` (`src/main.rs`) runs them, and so does
//! `witty-drainbench --services`, so a benchmark times the composition that
//! ships. What differs between the two is a [`Composition`] field: the
//! runtime and state folders, the agents' hook commands (the bench passes
//! none so no settings changes are offered or made), and [`OnFailure`].
//!
//! Prints nothing; failures the server survives are logged through `tracing`.
//!
//! As a composition root it may name any server-side crate, but it must not depend on the client's crates
//! (`witty-ui`, `witty-render`, `witty-preview`) or the tray's (`witty-tray`, `witty-dbus`). `witty-platform`, with its
//! feature `systemd-scopes`, brings `witty-dbus` in for the `witty-server` binary to ask for systemd scopes.

#[cfg(feature = "takeover-faults")]
pub mod takeover_faults;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use witty_agents::{
    AgentHost, AgentHostConfig, AgentHostError, AgentService, AntigravityAdapter,
    ClaudeCodeAdapter, ClaudeConfig, CodexAdapter, GenericAdapter, HostMessaging, SystemProcesses,
    SystemRunner, system_ancestors,
};
use witty_context::{GitProvider, HostConfig, HostSpawner};
use witty_core::{AgentAdapter, ContextSpawner, DatabaseProvider, ProgramProvider, SshProvider};
use witty_persist::{JsonConsentStore, JsonMessagingStore};
use witty_pty::{IntegrationDir, install_shell_integration};
use witty_server::{AgentEvents, Discovery, NoAgents, RouterInbox};

/// The hook socket's file name in the runtime folder.
pub const HOOK_SOCKET: &str = "hooks.sock";
/// The shell integration folder's name in the runtime folder.
pub const SHELL_INTEGRATION: &str = "shell-integration";

/// What [`compose`] does when a service cannot start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnFailure {
    /// `witty-server`: log it and run without that service (no shell
    /// integration, no hook socket, or no agent host at all).
    RunWithout,
    /// `witty-drainbench`: fail, since a bench that quietly ran a different
    /// server would report numbers for something else.
    Fail,
}

/// When the agent host gets its hook socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookSocket {
    /// [`compose`] binds it in the runtime folder.
    Bind,
    /// The caller gives it later (`AgentService::listen_hooks`): an upgrade's new server, which takes over the
    /// older server's socket or binds its own once that one let go (ADR-0037). [`Services::hook_socket`] names
    /// its path all the same. The user's answers about messages wait for the caller too (`AgentService::take_answers`).
    Later,
}

/// When the shell integration scripts are installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellIntegration {
    /// [`compose`] installs them in the runtime folder.
    Now,
    /// The caller installs them later ([`install_integration`]), once it holds the server: an upgrade's new server,
    /// whose scripts would otherwise replace the older server's under its shells while the upgrade can still abort
    /// (ADR-0055). [`Services::integration_dir`] is `None` until then.
    Later,
}

/// What differs between the callers of [`compose`].
#[derive(Clone, Debug)]
pub struct Composition {
    /// The runtime folder: the hook socket and the shell integration folder go here.
    pub runtime: PathBuf,
    /// The state folder: the consent stores go here.
    pub state: PathBuf,
    /// Claude Code's config folder and hook command ([`hook_command`]);
    /// `None` for no Claude Code adapter. An empty hook command leaves the
    /// Claude Code adapter without a global integration, so the agent host
    /// never offers or writes a `settings.json` change.
    pub claude: Option<ClaudeConfig>,
    /// The Codex adapter, configured independently of Claude Code.
    pub codex: CodexAdapter,
    /// What happens when a service cannot start.
    pub on_failure: OnFailure,
    /// When the hook socket is bound.
    pub hook_socket: HookSocket,
    /// When the shell integration scripts are installed.
    pub shell_integration: ShellIntegration,
}

impl Composition {
    /// `witty-drainbench --services`'s composition: the runtime and state
    /// folders given (the run's temporary ones), Claude Code's real config
    /// folder from the environment (`ClaudeConfig::from_env`), no hook
    /// command (so the agent host never offers or writes a `settings.json`
    /// change) and [`OnFailure::Fail`].
    #[must_use]
    pub fn bench(runtime: &Path, state: &Path) -> Self {
        Self::bench_with(runtime, state, ClaudeConfig::from_env(Vec::new()))
    }

    /// [`bench`](Self::bench) with Claude Code's config `claude`, whose hook
    /// command it drops, whatever it is.
    fn bench_with(runtime: &Path, state: &Path, claude: Option<ClaudeConfig>) -> Self {
        Self {
            runtime: runtime.to_path_buf(),
            state: state.to_path_buf(),
            codex: CodexAdapter::from_env(),
            claude: claude.map(|c| ClaudeConfig {
                hook_command: Vec::new(),
                ..c
            }),
            on_failure: OnFailure::Fail,
            hook_socket: HookSocket::Bind,
            shell_integration: ShellIntegration::Now,
        }
    }
}

/// The composed services, for the matching `witty_server::ServerConfig` fields.
pub struct Services {
    /// Resolves terminals' contexts: the git provider.
    pub context: Box<dyn ContextSpawner>,
    /// Say where a terminal's front program works: ssh.
    pub programs: Vec<Box<dyn ProgramProvider>>,
    /// The agent host, or [`NoAgents`] when it did not start.
    pub agents: Arc<dyn AgentService>,
    /// The registered launch commands and this platform's program finder.
    pub discovery: Discovery,
    /// The router's inbox, which the agent host sends into.
    pub inbox: RouterInbox,
    /// The hook socket's path for the terminals' environment.
    pub hook_socket: Option<String>,
    /// The installed shell integration scripts; `None` when they could not be installed, or are installed later
    /// ([`ShellIntegration::Later`]).
    pub integration_dir: Option<IntegrationDir>,
}

/// Builds the server's services as `c` says: the shell integration folder in
/// `c.runtime`, installed now or later as `c.shell_integration` says, the agent
/// host (Claude Code, Codex, Antigravity and generic adapters, the consent stores in `c.state`, the
/// hook socket in `c.runtime`, bound now or given later as `c.hook_socket`
/// says) and the git context host.
///
/// # Errors
/// Under [`OnFailure::Fail`], when the shell integration cannot be installed,
/// the hook socket cannot be bound, or the agent host cannot start. Under
/// [`OnFailure::RunWithout`] it does not fail.
pub fn compose(c: &Composition) -> anyhow::Result<Services> {
    let integration_dir = match c.shell_integration {
        ShellIntegration::Later => None,
        ShellIntegration::Now if c.on_failure == OnFailure::Fail => Some(
            install_shell_integration(&c.runtime.join(SHELL_INTEGRATION))
                .context("install shell integration")?,
        ),
        ShellIntegration::Now => install_integration(&c.runtime),
    };
    let inbox = RouterInbox::new();
    let runtime_dir = runtime_dir_to_name(&c.runtime);
    let codex = c.codex.clone().with_runtime_dir(runtime_dir);
    let adapters = registered_adapters(c.claude.clone(), codex);
    let programs = witty_platform::UnixPrograms::system();
    let programs = if cfg!(target_os = "macos") {
        programs.with_extra_dirs(vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
    } else {
        programs
    };
    let discovery = Discovery::new(Box::new(programs), &adapters);
    let (agents, hook_socket) = start_agents(c, &inbox.agent_events(), &adapters)?;
    // One guard for both probers: a dead mount stuck in one is refused by the other, under one cap.
    let guard = witty_context::ProbeGuard::new(witty_platform::mount_table());
    let git = witty_context::GitConfig::from_env().with_probe_guard(guard.clone());
    Ok(Services {
        context: Box::new(
            HostSpawner::new(
                vec![Box::new(GitProvider::with_config(git))],
                HostConfig::default(),
            )
            .with_probe_guard(guard),
        ),
        programs: vec![Box::new(SshProvider), Box::new(DatabaseProvider)],
        agents,
        discovery,
        inbox,
        hook_socket,
        integration_dir,
    })
}

/// Installs the shell integration scripts in the runtime folder `runtime`; `None` when they cannot be (logged: shells
/// then start without them).
#[must_use]
pub fn install_integration(runtime: &Path) -> Option<IntegrationDir> {
    install_shell_integration(&runtime.join(SHELL_INTEGRATION))
        .inspect_err(|e| {
            tracing::warn!(error = %e, "could not install shell integration; shells start without it");
        })
        .ok()
}

/// Every adapter the server registers: Claude Code when its config folder is
/// known (`claude`), Codex, Antigravity, then the generic adapter. The agent host and the hook
/// client both take this list, so a hook names only an adapter the host runs.
#[must_use]
pub fn registered_adapters(
    claude: Option<ClaudeConfig>,
    codex: CodexAdapter,
) -> Vec<Arc<dyn AgentAdapter>> {
    let mut adapters: Vec<Arc<dyn AgentAdapter>> = Vec::new();
    let command = claude.as_ref().map_or_default(|c| c.hook_command.clone());
    let gemini = std::env::var_os("HOME").map(|dir| PathBuf::from(dir).join(".gemini"));
    if let Some(config) = claude {
        adapters.push(Arc::new(ClaudeCodeAdapter::new(config)));
    }
    adapters.push(Arc::new(codex));
    adapters.push(Arc::new(AntigravityAdapter::new(gemini, command)));
    adapters.push(Arc::new(GenericAdapter::new()));
    adapters
}

/// Starts the agent host with the [`registered_adapters`] for `c`,
/// the consent stores in `c.state`, the hook socket in `c.runtime`, and
/// `events` as its sink. Returns the service and the hook socket's path for
/// the terminals' environment; with no host (under [`OnFailure::RunWithout`]: logged, and
/// terminals then run without agent features) the service does nothing and
/// there is no hook socket.
fn start_agents(
    c: &Composition,
    events: &AgentEvents,
    adapters: &[Arc<dyn AgentAdapter>],
) -> anyhow::Result<(Arc<dyn AgentService>, Option<String>)> {
    let path = c.runtime.join(HOOK_SOCKET);
    let start = |socket| {
        AgentHost::start(
            adapters.to_vec(),
            Box::new(JsonConsentStore::new(&c.state)),
            socket,
            Arc::new(events.clone()),
            Box::new(SystemProcesses::default()),
            AgentHostConfig::default(),
            messaging(&c.state, c.hook_socket == HookSocket::Later),
        )
    };
    if c.hook_socket == HookSocket::Later {
        return Ok(match start(None) {
            Ok(host) => (host, path.to_str().map(str::to_owned)),
            Err(e) if c.on_failure == OnFailure::Fail => {
                return Err(e).context("start the agent host");
            }
            Err(e) => {
                tracing::warn!(error = %e, "agent host not started; no agent features");
                (Arc::new(NoAgents), None)
            }
        });
    }
    Ok(match start_host(&path, c.on_failure, start)? {
        Some((host, socket)) => (host, socket),
        None => (Arc::new(NoAgents), None),
    })
}

/// The folder that has a user's runtime folders, for a program that was started without `XDG_RUNTIME_DIR`.
#[must_use]
pub fn usual_runtime_base() -> PathBuf {
    PathBuf::from(format!("/run/user/{}", witty_platform::own_euid()))
}

/// The `XDG_RUNTIME_DIR` that an MCP server needs to find the Witty with runtime folder `runtime`, when Codex starts it
/// without one; `None` when it finds that Witty anyway.
fn runtime_dir_to_name(runtime: &Path) -> Option<String> {
    let base = runtime
        .parent()
        .filter(|_| runtime.ends_with(witty_platform::APP_ID))?;
    (base != usual_runtime_base()).then(|| base.to_str().map(str::to_owned))?
}

/// What the agent host needs for messages between agents: the user's answers in `state`, and this server's environment
/// for the commands that wake agents. A variable that is not UTF-8 is left out. `later`: an older server may still use the
/// answers.
fn messaging(state: &Path, later: bool) -> HostMessaging {
    let utf8 = |(k, v): (OsString, OsString)| Some((k.into_string().ok()?, v.into_string().ok()?));
    HostMessaging {
        consent: Box::new(JsonMessagingStore::new(state)),
        consent_later: later,
        runner: Arc::new(SystemRunner),
        env: std::env::vars_os().filter_map(utf8).collect(),
        ancestors: system_ancestors(),
    }
}

/// Starts the agent host through `start` with the hook socket at `socket`.
/// Returns the host and the socket's path for the terminals' environment
/// (none when the path is not UTF-8: hooks then stay silent, the transcript
/// feed still works). Under [`OnFailure::RunWithout`], a socket that cannot
/// be bound (logged) leaves the host running without one, and `None` means
/// the host cannot start at all (logged).
///
/// # Errors
/// Under [`OnFailure::Fail`], when the socket cannot be bound or the host
/// cannot start.
fn start_host(
    socket: &Path,
    on_failure: OnFailure,
    start: impl Fn(Option<PathBuf>) -> Result<Arc<AgentHost>, AgentHostError>,
) -> anyhow::Result<Option<(Arc<AgentHost>, Option<String>)>> {
    let not_started = |e: AgentHostError| {
        tracing::warn!(error = %e, "agent host not started; no agent features");
        Ok(None)
    };
    match start(Some(socket.to_path_buf())) {
        Ok(host) => Ok(Some((host, socket.to_str().map(str::to_owned)))),
        Err(e) if on_failure == OnFailure::Fail => {
            Err(e).context("start the agent host with its hook socket")
        }
        Err(e @ AgentHostError::Listen { .. }) => {
            tracing::warn!(error = %e, "no hook socket; agents are followed without hooks");
            start(None).map_or_else(not_started, |host| Ok(Some((host, None))))
        }
        Err(e) => not_started(e),
    }
}

/// What Linux appends to `/proc/self/exe` once the running executable was
/// replaced or removed (an upgrade in place).
const DELETED_MARK: &str = " (deleted)";

/// The executable the hook command runs, from `exe` (`current_exe`): `exe`
/// itself, or, when Linux marks it [`DELETED_MARK`] after an upgrade in
/// place, the same path without the mark if `exists` finds a file there now
/// (the new build). `None` otherwise: no hook command, so no launch plan and
/// no consent offer, rather than hooks naming a file that is gone.
fn hook_exe(exe: &Path, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    match exe.to_str().and_then(|s| s.strip_suffix(DELETED_MARK)) {
        Some(live) => exists(Path::new(live)).then(|| PathBuf::from(live)),
        None => Some(exe.to_path_buf()),
    }
}

/// The hook client's command line before the adapter id: `exe` by absolute
/// path (ADR-0019), then `hook`, with `exe` from `hook_exe`. Empty, so no
/// hooks, when there is no `exe`, when it was removed, or when its path is
/// not UTF-8.
#[must_use]
pub fn hook_command(exe: Option<&Path>) -> Vec<String> {
    exe.and_then(|p| hook_exe(p, Path::exists))
        .and_then(|p| p.to_str().map(|s| vec![s.to_owned(), "hook".to_owned()]))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use witty_core::AgentIntegration;
    use witty_platform::listen_at;

    /// Creates `base`/`run` and `base`/`state`; returns them.
    fn folders(base: &Path, run: &str) -> (PathBuf, PathBuf) {
        let (runtime, state) = (base.join(run), base.join("state"));
        fs::create_dir_all(&runtime).unwrap();
        fs::create_dir_all(&state).unwrap();
        (runtime, state)
    }

    /// The entry in Codex's configuration has to name the folder of a second Witty, or its agents call the first one.
    #[test]
    fn only_an_unusual_runtime_folder_is_named() {
        let named = |p: &str| runtime_dir_to_name(Path::new(p));
        let own = format!("/run/user/{}/witty", witty_platform::own_euid());
        assert_eq!(named(&own), None);
        assert_eq!(named("/tmp/second/witty").as_deref(), Some("/tmp/second"));
        // Not one that an MCP server could find by its parent.
        assert_eq!(named("/tmp/bench"), None);
    }

    #[test]
    fn codex_restore_uses_the_saved_thread_instead_of_starting_over() {
        use witty_core::{AdapterId, AgentSessionId, SavedAgent, SavedTerminal};
        let id = "01234567-89ab-7def-8012-3456789abcde";
        let saved = SavedTerminal {
            running: Some("codex".into()),
            agent: Some(SavedAgent {
                adapter: AdapterId::new("codex").unwrap(),
                session: Some(AgentSessionId::new(id).unwrap()),
            }),
            ..SavedTerminal::default()
        };
        let adapters = registered_adapters(None, CodexAdapter::new(None));
        let held = saved.held_command(&|adapter, session| {
            adapters
                .iter()
                .find(|a| &a.id() == adapter)?
                .resume_command(session)
        });
        assert_eq!(
            held,
            Some(format!(
                "/usr/bin/env TERM_PROGRAM=witty+kitty codex resume {id}"
            ))
        );
    }

    #[test]
    fn antigravity_restore_uses_the_saved_conversation_instead_of_starting_over() {
        use witty_core::{AdapterId, AgentSessionId, SavedAgent, SavedTerminal};
        let id = "01234567-89ab-7def-8012-3456789abcde";
        let saved = SavedTerminal {
            running: Some("agy".into()),
            agent: Some(SavedAgent {
                adapter: AdapterId::new("antigravity").unwrap(),
                session: Some(AgentSessionId::new(id).unwrap()),
            }),
            ..SavedTerminal::default()
        };
        let adapters = registered_adapters(None, CodexAdapter::new(None));
        let held = saved.held_command(&|adapter, session| {
            adapters
                .iter()
                .find(|a| &a.id() == adapter)?
                .resume_command(session)
        });
        assert_eq!(held, Some(format!("agy --conversation {id}")));
    }

    /// Claude Code's config in `dir` as the server builds it: with a hook
    /// command, which offers a `settings.json` change.
    fn claude_at(dir: &Path) -> ClaudeConfig {
        ClaudeConfig {
            config_dir: dir.to_path_buf(),
            hook_command: vec!["/opt/witty/witty-server".into(), "hook".into()],
        }
    }

    /// `witty-drainbench --services` reads the owner's real Claude Code config
    /// folder; it must never offer or write a `settings.json` change.
    #[test]
    fn bench_services_offer_no_settings_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = tmp.path().join("claude");
        fs::create_dir(&claude).unwrap();
        let settings = claude.join("settings.json");
        // Without Witty's hooks: a file the server would offer to change.
        let original: &[u8] = br#"{"model":"opus","hooks":{}}"#;
        fs::write(&settings, original).unwrap();
        let (runtime, state) = folders(tmp.path(), "run");
        // The exact composition witty-drainbench runs, given a Claude config
        // that has a hook command: the bench drops it.
        let spec = Composition::bench_with(&runtime, &state, Some(claude_at(&claude)));
        let config = spec.claude.as_ref().expect("a Claude Code config");
        assert_eq!(config.config_dir, claude);
        assert_eq!(config.hook_command, Vec::<String>::new());

        // The agent host offers a change only for an adapter's global
        // integration (`Consent::offer`), and writes only that.
        let adapters = registered_adapters(spec.claude.clone(), spec.codex.clone());
        assert_eq!(
            adapters.len(),
            4,
            "Claude Code, Codex, Antigravity and generic"
        );
        for a in &adapters {
            let Some(integration) = a.integration() else {
                continue;
            };
            assert!(
                integration.global_integration().is_none(),
                "{} offers a change",
                a.id()
            );
            assert!(
                integration.apply_integration(Some(original)).is_err(),
                "{}",
                a.id()
            );
        }
        // The check can see an offer: the server's hook command offers one, for this very file.
        assert!(
            registered_adapters(Some(claude_at(&claude)), CodexAdapter::new(None))
                .iter()
                .any(|a| {
                    a.integration()
                        .and_then(AgentIntegration::global_integration)
                        .is_some_and(|g| Path::new(&g.path) == settings)
                })
        );

        let services = compose(&spec).expect("the bench's services");
        assert_eq!(
            services.hook_socket.as_deref(),
            runtime.join(HOOK_SOCKET).to_str()
        );
        assert_eq!(
            services.integration_dir.as_ref().map(IntegrationDir::path),
            Some(runtime.join(SHELL_INTEGRATION).as_path())
        );
        drop(services);
        assert_eq!(
            fs::read(&settings).unwrap(),
            original,
            "settings.json changed"
        );
        let names: Vec<_> = fs::read_dir(&claude)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"], "the config folder gained files");

        // No Claude Code config folder: Codex, Antigravity and generic remain.
        let (run_none, _) = folders(tmp.path(), "run-none");
        let none = Composition::bench_with(&run_none, &state, None);
        assert_eq!(none.claude, None);
        assert_eq!(
            registered_adapters(none.claude.clone(), none.codex.clone()).len(),
            3
        );
        drop(compose(&none).expect("services without Claude Code"));
        // A config folder that does not exist is not created.
        let missing = tmp.path().join("no-claude");
        let (missing_run, _) = folders(tmp.path(), "run-gone");
        let gone = Composition::bench_with(&missing_run, &state, Some(claude_at(&missing)));
        drop(compose(&gone).expect("services with a missing config folder"));
        assert!(!missing.exists(), "the config folder was created");

        // A hook socket another server holds, under each policy.
        let (held, _) = folders(tmp.path(), "run-held");
        let _other = listen_at(&held.join(HOOK_SOCKET)).unwrap();
        let fail = Composition::bench_with(&held, &state, Some(claude_at(&claude)));
        assert!(
            compose(&fail).is_err(),
            "the bench runs without its hook socket"
        );
        let lenient = Composition {
            on_failure: OnFailure::RunWithout,
            ..fail
        };
        let services = compose(&lenient).expect("the server runs without the hook socket");
        assert_eq!(services.hook_socket, None);
        drop(services);
        assert_eq!(
            fs::read(&settings).unwrap(),
            original,
            "settings.json changed"
        );
    }

    #[test]
    fn every_program_provider_is_registered() {
        let tmp = tempfile::tempdir().unwrap();
        let (runtime, state) = folders(tmp.path(), "run");
        let services = compose(&Composition::bench_with(&runtime, &state, None)).expect("services");
        let ids: Vec<_> = services.programs.iter().map(|p| p.id()).collect();
        assert_eq!(ids, ["ssh", "database"]);
    }

    /// The shell integration folder cannot be made (a file is in its place):
    /// the server runs without it, the bench fails.
    #[test]
    fn integration_folder_follows_the_failure_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let (runtime, state) = folders(tmp.path(), "run");
        let spec = Composition {
            on_failure: OnFailure::RunWithout,
            ..Composition::bench_with(&runtime, &state, None)
        };
        fs::write(runtime.join(SHELL_INTEGRATION), b"not a folder").unwrap();
        let services = compose(&spec).expect("the server runs without shell integration");
        assert!(services.integration_dir.is_none());
        assert!(services.hook_socket.is_some());
        drop(services);
        let (run2, _) = folders(tmp.path(), "run2");
        let spec = Composition::bench_with(&run2, &state, None);
        fs::write(spec.runtime.join(SHELL_INTEGRATION), b"not a folder").unwrap();
        assert!(compose(&spec).is_err());
    }

    /// An upgrade's new server installs the scripts itself once it holds the server: composing for it installs
    /// none, and [`install_integration`] installs them where `Now` would.
    #[test]
    fn a_later_shell_integration_installs_nothing_until_asked() {
        let tmp = tempfile::tempdir().unwrap();
        let (runtime, state) = folders(tmp.path(), "run");
        let spec = Composition {
            on_failure: OnFailure::RunWithout,
            shell_integration: ShellIntegration::Later,
            ..Composition::bench_with(&runtime, &state, None)
        };
        let services = compose(&spec).expect("the services");
        assert!(services.integration_dir.is_none());
        assert!(!runtime.join(SHELL_INTEGRATION).exists(), "installed early");
        drop(services);
        let dir = install_integration(&runtime).expect("the scripts install");
        assert_eq!(dir.path(), runtime.join(SHELL_INTEGRATION));
        assert!(
            runtime
                .join(SHELL_INTEGRATION)
                .join("bash")
                .join("witty.bash")
                .is_file()
        );
    }

    /// After an upgrade in place `/proc/self/exe` reads
    /// "<path> (deleted)"; the hook command names the new file at `<path>`,
    /// and no file there means no hook command at all.
    #[test]
    fn hook_exe_strips_the_deleted_mark_only_for_a_live_file() {
        let live = Path::new("/opt/witty/witty-server");
        let deleted = Path::new("/opt/witty/witty-server (deleted)");
        let there = |p: &Path| p == live;
        let gone = |_: &Path| false;
        assert_eq!(hook_exe(live, gone), Some(live.to_path_buf()));
        assert_eq!(hook_exe(deleted, there), Some(live.to_path_buf()));
        assert_eq!(hook_exe(deleted, gone), None);
        assert_eq!(hook_command(None), Vec::<String>::new());
        let removed = Path::new("/no/such/witty-server (deleted)");
        assert_eq!(hook_command(Some(removed)), Vec::<String>::new());
        assert_eq!(hook_command(Some(live)), [live.to_str().unwrap(), "hook"]);
    }

    /// m32: a hook socket that cannot be bound leaves the agent host running
    /// without one (transcripts still feed the activity) instead of no agent
    /// features at all; the bench's policy fails instead.
    #[test]
    fn agent_host_starts_without_a_hook_socket_it_cannot_bind() {
        let dir = tempfile::tempdir().unwrap();
        let start = |socket| {
            AgentHost::start(
                vec![Arc::new(GenericAdapter::new())],
                Box::new(JsonConsentStore::new(dir.path())),
                socket,
                Arc::new(RouterInbox::new().agent_events()),
                Box::new(SystemProcesses::default()),
                AgentHostConfig::default(),
                HostMessaging::off(),
            )
        };
        let unbindable = dir.path().join("missing-dir").join(HOOK_SOCKET);
        let (_host, socket) = start_host(&unbindable, OnFailure::RunWithout, start)
            .unwrap()
            .expect("a host without the socket");
        assert_eq!(socket, None, "no socket for the terminals' environment");
        assert!(start_host(&unbindable, OnFailure::Fail, start).is_err());
        let good = dir.path().join(HOOK_SOCKET);
        let (_host, socket) = start_host(&good, OnFailure::Fail, start)
            .unwrap()
            .expect("a host");
        assert_eq!(socket.as_deref(), good.to_str());
    }
}
