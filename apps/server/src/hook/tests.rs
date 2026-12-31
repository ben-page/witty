use super::*;
use std::io::{BufRead, BufReader, Cursor};
use std::path::PathBuf;
use std::time::Instant;
use witty_agents::HOOK_LINE_MAX;
use witty_core::AgentIntegration;
use witty_platform::listen_at;

const PAYLOAD: &str =
    r#"{"hook_event_name":"SessionStart","session_id":"s-1","tool_response":"dropped"}"#;

/// The adapters the server registers, with a Claude config folder that need not exist.
fn registered() -> Vec<Arc<dyn AgentAdapter>> {
    registered_adapters(
        Some(ClaudeConfig {
            config_dir: PathBuf::from("/no/such/.claude"),
            hook_command: vec!["/opt/witty/witty-server".into(), "hook".into()],
        }),
        CodexAdapter::new(None),
    )
}

/// The agent ids `profiles` name that none of `adapters` has.
fn unregistered_agents(
    profiles: &[witty_config::Profile],
    adapters: &[Arc<dyn AgentAdapter>],
) -> Vec<String> {
    let ids: Vec<String> = adapters.iter().map(|a| a.id().to_string()).collect();
    profiles
        .iter()
        .filter_map(|p| p.agent.clone())
        .filter(|agent| !ids.contains(agent))
        .collect()
}

#[test]
fn default_agent_profiles_name_registered_adapters() {
    let profiles = witty_config::default_profiles();
    assert!(
        profiles.iter().any(|p| p.agent.is_some()),
        "no agent profile to check"
    );
    assert_eq!(
        unregistered_agents(&profiles, &registered()),
        Vec::<String>::new()
    );
}

/// A profile that names no agent needs no adapter; one that names an absent adapter is found.
#[test]
fn unregistered_agents_ignores_profiles_without_one() {
    let mut none = witty_config::Profile::default();
    none.name = "plain".into();
    let mut gone = witty_config::Profile::default();
    gone.name = "gone".into();
    gone.agent = Some("no-such-agent".into());
    assert_eq!(
        unregistered_agents(&[none, gone], &registered()),
        ["no-such-agent"]
    );
}

/// With no `HOME` there is no Claude Code adapter; the generic one is still registered, last.
#[test]
fn specific_adapters_precede_generic_with_or_without_claude() {
    let adapters = registered_adapters(None, CodexAdapter::new(None));
    let ids: Vec<String> = adapters.iter().map(|a| a.id().to_string()).collect();
    assert_eq!(ids, ["codex", "antigravity", "generic"]);
    let registered = registered()
        .iter()
        .map(|a| a.id().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        registered,
        ["claude-code", "codex", "antigravity", "generic"]
    );
}

/// Runs the hook client for `adapter` (none: a bare `hook`) over `adapters`, as terminal 5.
fn hook(
    adapters: Vec<Arc<dyn AgentAdapter>>,
    adapter: Option<&str>,
    stdin: &str,
    socket: &Path,
) -> ExitCode {
    hook_client(
        Cursor::new(stdin.as_bytes().to_vec()),
        adapter,
        move || adapters,
        || Some(AGENT),
        Some("5".into()),
        Some(socket.as_os_str().to_owned()),
    )
}

/// The next line the hook socket receives.
fn next_line(listener: &witty_platform::Listener) -> String {
    let stream = witty_platform::accept(listener).unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    line
}

/// Asserts the hook client sent nothing before this: a bare hook sent now is the next line.
fn assert_sent_nothing(listener: &witty_platform::Listener, socket: &Path) {
    assert_eq!(hook(registered(), None, PAYLOAD, socket), ExitCode::SUCCESS);
    assert_eq!(
        next_line(listener),
        REDUCED_LINE,
        "an earlier line was sent"
    );
}

/// The agent process that runs the hooks.
const AGENT: AgentProcess = AgentProcess {
    pid: 42,
    start_ticks: 7,
};

const REDUCED_LINE: &str = "{\"terminal\":5,\"adapter\":\"claude-code\",\"process\":{\"pid\":42,\"start_ticks\":7},\"event\":{\"hook_event_name\":\"SessionStart\",\"session_id\":\"s-1\"}}\n";

/// A test adapter whose integration reduces every hook to `{"by":"<id>"}`, or panics.
struct Named {
    id: &'static str,
    panics: bool,
}

struct Silent;

impl witty_core::AgentMonitor for Silent {
    fn handle(&mut self, _: witty_core::AgentInput) -> Vec<witty_core::AgentOutput> {
        Vec::new()
    }
}

impl AgentAdapter for Named {
    fn id(&self) -> AdapterId {
        AdapterId::new(self.id).unwrap()
    }
    fn display_name(&self) -> String {
        self.id.to_owned()
    }
    fn detect(&self, _: &witty_core::DetectContext) -> witty_core::Detection {
        witty_core::Detection::No
    }
    fn monitor(
        &self,
        _: witty_core::MonitorContext,
    ) -> (
        Box<dyn witty_core::AgentMonitor>,
        Vec<witty_core::AgentOutput>,
    ) {
        (Box::new(Silent), Vec::new())
    }
    fn integration(&self) -> Option<&dyn AgentIntegration> {
        Some(self)
    }
}

impl AgentIntegration for Named {
    fn global_integration(&self) -> Option<witty_core::GlobalIntegration> {
        None
    }
    fn integration_present(&self, _: Option<&[u8]>) -> bool {
        false
    }
    fn apply_integration(&self, _: Option<&[u8]>) -> Result<Vec<u8>, witty_core::IntegrationError> {
        Err(witty_core::IntegrationError::Unsupported("test".into()))
    }
    fn reduce_hook(&self, _: &[u8]) -> Option<Vec<u8>> {
        assert!(!self.panics, "a panicking reduce_hook");
        Some(format!("{{\"by\":\"{}\"}}", self.id).into_bytes())
    }
}

#[test]
fn hook_client_exits_zero_without_env() {
    let started = Instant::now();
    assert_eq!(
        hook_client(
            Cursor::new(PAYLOAD.as_bytes().to_vec()),
            None,
            registered,
            || None,
            None,
            None
        ),
        ExitCode::SUCCESS
    );
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("hooks.sock").into_os_string();
    // No server listening, a bad terminal id, or a payload that is not JSON: still 0.
    for (terminal, socket, stdin) in [
        (Some("5"), Some(missing.clone()), PAYLOAD),
        (Some("x"), Some(missing.clone()), PAYLOAD),
        (Some("5"), None, PAYLOAD),
        (Some("5"), Some(missing.clone()), "not json"),
    ] {
        assert_eq!(
            hook_client(
                Cursor::new(stdin.as_bytes().to_vec()),
                None,
                registered,
                || None,
                terminal.map(Into::into),
                socket
            ),
            ExitCode::SUCCESS
        );
    }
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn hook_client_sends_one_reduced_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    assert_eq!(
        hook(registered(), Some("claude-code"), PAYLOAD, &path),
        ExitCode::SUCCESS
    );
    assert_eq!(next_line(&listener), REDUCED_LINE);
}

/// The line names the adapter the argument names, and carries that adapter's reduction.
#[test]
fn hook_client_sends_the_adapter_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    let mut adapters = registered();
    adapters.push(Arc::new(Named {
        id: "other",
        panics: false,
    }));
    assert_eq!(
        hook(adapters, Some("other"), PAYLOAD, &path),
        ExitCode::SUCCESS
    );
    assert_eq!(
        next_line(&listener),
        "{\"terminal\":5,\"adapter\":\"other\",\"process\":{\"pid\":42,\"start_ticks\":7},\"event\":{\"by\":\"other\"}}\n"
    );
}

/// A global hook installed before hook commands named their adapter runs a bare `hook`.
#[test]
fn bare_hook_means_claude_code() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    assert_eq!(hook(registered(), None, PAYLOAD, &path), ExitCode::SUCCESS);
    assert_eq!(next_line(&listener), REDUCED_LINE);
}

#[test]
fn hook_for_an_unknown_adapter_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    // Unknown; not a valid id; registered but with no integration (no hooks to reduce).
    for id in ["nobody", "Claude", "", "a b", "generic"] {
        assert_eq!(
            hook(registered(), Some(id), PAYLOAD, &path),
            ExitCode::SUCCESS,
            "{id:?}"
        );
    }
    assert_sent_nothing(&listener, &path);
}

#[test]
fn hook_client_survives_a_panicking_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    let adapters: Vec<Arc<dyn AgentAdapter>> = vec![Arc::new(Named {
        id: "panicky",
        panics: true,
    })];
    assert_eq!(
        hook(adapters, Some("panicky"), PAYLOAD, &path),
        ExitCode::SUCCESS
    );
    assert_sent_nothing(&listener, &path);
}

/// The adapter list is built under the same guard: a panic while building it
/// (an adapter's constructor) also exits 0 and sends nothing.
#[test]
fn hook_client_survives_a_panic_building_the_adapters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    let exit = hook_client(
        Cursor::new(PAYLOAD.as_bytes().to_vec()),
        None,
        || -> Vec<Arc<dyn AgentAdapter>> { panic!("a panicking adapter constructor") },
        || Some(AGENT),
        Some("5".into()),
        Some(path.as_os_str().to_owned()),
    );
    assert_eq!(exit, ExitCode::SUCCESS);
    assert_sent_nothing(&listener, &path);
}

/// The id is part of the line's size: an event that would fit only without it is dropped
/// whole, never cut.
#[test]
fn an_event_that_fits_only_without_the_id_is_dropped_whole() {
    // The JSON text of `n` U+0001 characters: each is escaped again, to 6 bytes, when
    // reduced.
    let ctrl = |n: usize| "\\u0001".repeat(n);
    let payload = |pad: usize| {
        format!(
            r#"{{"hook_event_name":"Stop","cwd":"{c}","source":"{c}","reason":"{c}","tool_name":"{c}","notification_type":"{c}","message":"{m}","session_id":"{p}"}}"#,
            c = ctrl(2048),
            m = ctrl(500),
            p = "a".repeat(pad),
        )
    };
    let adapters = registered();
    let claude = adapters
        .iter()
        .find(|a| a.id() == AdapterId::new(CLAUDE_CODE_ID).expect("adapter id"))
        .unwrap();
    let reduced = |pad: usize| {
        claude
            .integration()
            .unwrap()
            .reduce_hook(payload(pad).as_bytes())
            .unwrap()
            .len()
    };
    // The event that makes the line without the id exactly the longest the socket takes.
    let fits_without_id = HOOK_LINE_MAX + 1
        - "{\"terminal\":5,\"process\":{\"pid\":42,\"start_ticks\":7},\"event\":".len()
        - "}\n".len();
    let pad = fits_without_id - reduced(0);
    assert!(pad <= 2048, "{pad}");
    assert_eq!(reduced(pad), fits_without_id);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let listener = listen_at(&path).unwrap();
    assert_eq!(
        hook(registered(), None, &payload(pad), &path),
        ExitCode::SUCCESS
    );
    assert_sent_nothing(&listener, &path);
    // One byte less and it fits with the id.
    let shorter = HOOK_LINE_MAX + 1
        - "{\"terminal\":5,\"adapter\":\"claude-code\",\"process\":{\"pid\":42,\"start_ticks\":7},\"event\":".len()
        - "}\n".len();
    let pad = shorter - reduced(0);
    assert_eq!(
        hook(registered(), None, &payload(pad), &path),
        ExitCode::SUCCESS
    );
    assert_eq!(next_line(&listener).len(), HOOK_LINE_MAX + 1);
}

/// Stdin that never ends.
struct Endless(crossbeam_channel::Receiver<()>);

impl std::io::Read for Endless {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        let _ = self.0.recv();
        Ok(0)
    }
}

#[test]
fn hook_client_gives_up_after_a_second() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.sock");
    let _listener = listen_at(&path).unwrap();
    let (_keep, rx) = crossbeam_channel::bounded(0);
    let started = Instant::now();
    assert_eq!(
        hook_client(
            Endless(rx),
            None,
            registered,
            || Some(AGENT),
            Some("5".into()),
            Some(path.into_os_string())
        ),
        ExitCode::SUCCESS
    );
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(900), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}

/// The agents the settings dialog offers are exactly the registered adapters (bar the generic one).
#[test]
fn known_agents_are_registered_adapters() {
    let adapters = registered();
    let have: Vec<(String, String)> = adapters
        .iter()
        .map(|a| (a.id().to_string(), a.display_name().clone()))
        .collect();
    for (id, name) in witty_config::KNOWN_AGENTS {
        assert!(
            have.contains(&((*id).to_owned(), (*name).to_owned())),
            "{id} / {name} is not a registered adapter: {have:?}"
        );
    }
    for (id, _) in &have {
        assert!(
            id == "generic" || witty_config::KNOWN_AGENTS.iter().any(|(k, _)| k == id),
            "registered adapter {id} is not in KNOWN_AGENTS"
        );
    }
}

#[test]
fn codex_hook_client_with_no_claude_sends_a_reduced_named_event() {
    let tmp = tempfile::tempdir().unwrap();
    let socket = tmp.path().join("hooks.sock");
    let listener = listen_at(&socket).unwrap();
    let payload = r#"{"hook_event_name":"SessionStart","session_id":"bbbb0002-bbbb-4bbb-8bbb-000000000002","transcript_path":"/not/a/rollout"}"#;
    let command = hook_command(Some(Path::new("/opt/witty/witty-server")));
    let codex = CodexAdapter::new(Some(tmp.path().to_owned())).with_hook_command(command);
    let adapters = registered_adapters(None, codex);
    let codex = adapters
        .iter()
        .find(|a| a.id().as_str() == "codex")
        .unwrap();
    let global = codex.integration().unwrap().global_integration().unwrap();
    assert!(global.addition.contains("hook codex"));
    let reduced = codex
        .integration()
        .unwrap()
        .reduce_hook(payload.as_bytes())
        .unwrap();
    assert_eq!(
        hook(adapters, Some("codex"), payload, &socket),
        ExitCode::SUCCESS
    );
    assert_eq!(
        next_line(&listener).as_bytes(),
        hook_line(5, &AdapterId::new("codex").unwrap(), Some(AGENT), &reduced).unwrap()
    );
}
