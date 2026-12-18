//! The test binary supplies a synthetic askpass client. The `git` module checks
//! precedence of a fixture credential helper. No network, user configuration,
//! user runtime directory or real identity is consulted.

mod git;

use super::*;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt as _;
use std::sync::Mutex;
use std::thread;
use tempfile::TempDir;
use witty_core::git::write::Prompt;

struct Window {
    seen: Mutex<Vec<(Prompt, String)>>,
    answer: Option<&'static str>,
}

impl Window {
    fn new(answer: Option<&'static str>) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            answer,
        }
    }
}

impl Control for Window {
    fn prompt(&self, kind: Prompt, message: &str) -> Option<String> {
        self.seen.lock().unwrap().push((kind, message.to_owned()));
        self.answer.map(str::to_owned)
    }
}

fn variable(cmd: &Command, name: &str) -> OsString {
    cmd.get_envs()
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| value)
        .unwrap()
        .to_owned()
}

fn fixture() -> (TempDir, Bridge, Command) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.env_clear()
        .env("XDG_RUNTIME_DIR", temp.path())
        .env("SSH_AUTH_SOCK", "existing-agent");
    let bridge = Bridge::start(&mut cmd, &std::env::current_exe().unwrap()).unwrap();
    assert!(
        bridge.listener.is_some(),
        "private test socket is available"
    );
    (temp, bridge, cmd)
}

fn ask(
    bridge: &mut Bridge,
    cmd: &Command,
    window: &dyn Control,
    prompt: &str,
) -> (Result<(), Problem>, Option<String>) {
    let path = variable(cmd, SOCKET);
    let caps = variable(cmd, CAPS);
    let owner = std::process::id();
    thread::scope(|scope| {
        let client =
            scope.spawn(|| exchange(Path::new(&path), owner, caps.as_encoded_bytes(), prompt));
        let until = Instant::now() + Duration::from_secs(5);
        let result = loop {
            if client.is_finished() {
                break Ok(());
            }
            if let Err(err) = bridge.poll(window) {
                break Err(err);
            }
            assert!(Instant::now() < until);
            thread::yield_now();
        };
        (result, client.join().unwrap())
    })
}

#[test]
fn a_child_helper_inherits_only_the_one_operation_and_checks_the_server_identity() {
    const TEST_ARG: &str = "WITTY_SYNTHETIC_PROMPT";
    if let Some(prompt) = std::env::var_os(TEST_ARG) {
        let reply = dispatch(std::iter::once(prompt));
        assert!(matches!(reply,Some((true,value)) if value=="synthetic"));
        assert_eq!(dispatch(std::iter::empty()), Some((false, String::new())));
        return;
    }
    let (_temp, mut bridge, mut cmd) = fixture();
    let window = Window::new(Some("synthetic"));
    let mut child=cmd.env(TEST_ARG,"Password for 'https://example.invalid': ")
        .args(["--exact","askpass::tests::a_child_helper_inherits_only_the_one_operation_and_checks_the_server_identity"])
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(result) = child.try_wait().unwrap() {
            assert!(result.success());
            break;
        }
        if Instant::now() >= deadline || bridge.poll(&window).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("failed to supervise synthetic askpass child");
        }
        thread::yield_now();
    }
    assert_eq!(window.seen.lock().unwrap().len(), 1);
}

#[test]
fn only_a_bounded_number_of_helpers_can_prompt_for_one_command() {
    let (_temp, mut bridge, cmd) = fixture();
    let window = Window::new(Some("synthetic"));
    for _ in 0..SLOTS {
        let (result, answer) = ask(&mut bridge, &cmd, &window, "Password:");
        assert!(result.is_ok() && answer.is_some());
    }
    let (result, answer) = ask(&mut bridge, &cmd, &window, "Password:");
    assert!(result.is_err() && answer.is_none());
    assert_eq!(window.seen.lock().unwrap().len(), SLOTS);
}

#[test]
fn unsafe_questions_and_unknown_protocols_are_rejected() {
    for raw in [
        "Password for 'untrusted://example.invalid/private':",
        "Unexpected question:",
        "Password for 'https://host.invalid/\\nsecret':\nEnter passphrase:",
        "The authenticity of host 'host.invalid' can't be established.\nAre you sure you want to continue connecting (yes/no)?",
    ] {
        assert!(question::parse(raw).is_none());
    }
    let (_, safe) =
        question::parse("Password for 'http://person@example.invalid/private':").unwrap();
    assert!(safe.contains("HTTP") && !safe.contains("person") && !safe.contains("private"));
}

#[test]
fn untrusted_path_characters_never_become_a_git_shell_command() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let program = tmp.path().join("witty server;$unexpected");
    let mut cmd = Command::new("git");
    cmd.env_clear().env("XDG_RUNTIME_DIR", tmp.path());
    let bridge = Bridge::start(&mut cmd, &program).unwrap();
    let helper = PathBuf::from(variable(&cmd, "GIT_ASKPASS"));
    assert!(executable_name(helper.as_os_str()));
    assert_eq!(std::fs::read_link(&helper).unwrap(), program);
    drop(bridge);
    assert!(std::fs::symlink_metadata(&helper).is_err());
}

#[test]
fn username_and_password_use_distinct_capabilities_and_keep_the_agent() {
    let (_temp, mut bridge, cmd) = fixture();
    assert!(cmd.get_args().next().is_none());
    assert_eq!(variable(&cmd, "SSH_AUTH_SOCK"), "existing-agent");
    assert_eq!(variable(&cmd, "SSH_ASKPASS_REQUIRE"), "force");
    assert_eq!(variable(&cmd, "GIT_TERMINAL_PROMPT"), "0");
    let window = Window::new(Some("synthetic"));
    assert!(!bridge.prompted());
    for prompt in [
        "Username for 'https://example.invalid/private': ",
        "Password for 'https://private@example.invalid/path?secret': ",
    ] {
        let (status, reply) = ask(&mut bridge, &cmd, &window, prompt);
        status.unwrap();
        assert_eq!(reply.as_deref(), Some("synthetic"));
    }
    let asked = window.seen.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].0, Prompt::Username);
    assert_eq!(asked[1].0, Prompt::Secret);
    assert!(asked.iter().all(|(_, s)| s.contains("example.invalid")
        && !s.contains("private")
        && !s.contains("secret")));
    assert!(bridge.prompted());
    let path = variable(&cmd, SOCKET);
    drop(bridge);
    assert!(!Path::new(&path).exists());
}

#[test]
fn replay_and_malformed_capabilities_never_reach_the_window() {
    let (_temp, mut bridge, mut cmd) = fixture();
    let window = Window::new(Some("synthetic"));
    let prompt = "Password for 'https://example.invalid': ";
    ask(&mut bridge, &cmd, &window, prompt).0.unwrap();
    let mut caps = variable(&cmd, CAPS).into_string().unwrap();
    let old = caps[..TOKEN].to_owned();
    caps.replace_range(TOKEN..TOKEN * 2, &old);
    cmd.env(CAPS, caps);
    let (result, answer) = ask(&mut bridge, &cmd, &window, prompt);
    assert!(result.is_err() && answer.is_none());
    assert_eq!(window.seen.lock().unwrap().len(), 1);
}

#[test]
fn refusal_empty_and_oversized_replies_never_reach_the_helper() {
    for reply in [None, Some(""), Some("first\nsecond"), Some("bad\0data")] {
        let (_temp, mut bridge, cmd) = fixture();
        let window = Window::new(reply);
        let (result, answer) = ask(
            &mut bridge,
            &cmd,
            &window,
            "Enter passphrase for key '/private/key': ",
        );
        assert!(result.is_err() && answer.is_none());
        assert!(!window.seen.lock().unwrap()[0].1.contains("/private"));
    }
    assert!(!valid(&"a".repeat(MAX_ANSWER + 1)));
}

#[test]
fn host_confirmation_requires_a_fingerprint_and_an_explicit_yes() {
    let print = format!("SHA256:{}", "A".repeat(43));
    let prompt = format!(
        "The authenticity of host 'host.invalid (192.0.2.1)' can't be established.\nED25519 key fingerprint is {print}.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? "
    );
    for reply in [Some("yes"), Some("no"), None] {
        let (_temp, mut bridge, cmd) = fixture();
        let window = Window::new(reply);
        let (result, answer) = ask(&mut bridge, &cmd, &window, &prompt);
        assert_eq!(result.is_ok(), reply == Some("yes"));
        assert_eq!(answer.as_deref(), reply.filter(|v| *v == "yes"));
        let asked = window.seen.lock().unwrap();
        assert_eq!(asked[0].0, Prompt::Host);
        assert!(asked[0].1.contains("host.invalid") && asked[0].1.contains(&print));
    }
    let (_temp, mut bridge, cmd) = fixture();
    let window = Window::new(Some("yes"));
    let (_, answer) = ask(
        &mut bridge,
        &cmd,
        &window,
        &prompt.replace(&print, "unknown"),
    );
    assert!(answer.is_none());
    assert!(window.seen.lock().unwrap().is_empty());
}

#[test]
fn stalled_client_cannot_block_supervision_or_trigger_a_prompt() {
    let (_temp, mut bridge, cmd) = fixture();
    let window = Window::new(Some("synthetic"));
    let _stream = witty_platform::connect_trusted_at(Path::new(&variable(&cmd, SOCKET))).unwrap();
    bridge.poll(&window).unwrap();
    bridge.pending.as_mut().unwrap().deadline = Instant::now();
    assert!(bridge.poll(&window).is_err());
    assert!(window.seen.lock().unwrap().is_empty());
}

#[test]
fn background_requests_and_disconnected_windows_cannot_pass_an_answer() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Disconnected {
        asked: AtomicBool,
        background: bool,
    }
    impl Control for Disconnected {
        fn background(&self) -> bool {
            self.background
        }
        fn cancelled(&self) -> bool {
            self.asked.load(Ordering::Relaxed)
        }
        fn prompt(&self, _kind: Prompt, _message: &str) -> Option<String> {
            self.asked.store(true, Ordering::Relaxed);
            Some("unavailable".into())
        }
    }
    for background in [false, true] {
        let (_temp, mut bridge, cmd) = fixture();
        let window = Disconnected {
            asked: AtomicBool::new(false),
            background,
        };
        let (result, reply) = ask(&mut bridge, &cmd, &window, "Password:");
        assert!(result.is_err() && reply.is_none());
        assert_eq!(window.asked.load(Ordering::Relaxed), !background);
    }
}

#[test]
fn no_answer_to_an_oversized_message_or_unexpected_server_process() {
    let (_temp, mut bridge, cmd) = fixture();
    let path = variable(&cmd, SOCKET);
    let caps = variable(&cmd, CAPS);
    let window = Window::new(None);
    let stream = connect_trusted_at(Path::new(&path)).unwrap();
    bridge.poll(&window).unwrap();
    let mut io = &stream;
    let mut slot = [0u8; 1];
    io.read_exact(&mut slot).unwrap();
    assert_eq!(slot, [0]);
    let mut packet = caps.as_encoded_bytes()[..TOKEN].to_vec();
    packet.extend([b'x'; MAX_QUESTION + 1]);
    io.write_all(&packet).unwrap();
    shutdown_stream_write(&stream).unwrap();
    assert!(bridge.poll(&window).is_err());
    assert!(window.seen.lock().unwrap().is_empty());
    assert!(
        exchange(
            Path::new(&path),
            u32::MAX,
            caps.as_encoded_bytes(),
            "Password:"
        )
        .is_none()
    );
}

#[test]
fn a_host_key_warning_and_a_bare_login_never_become_a_password_question() {
    assert!(question::parse("private-user's password:").is_none());
    let (_, question) = question::parse("private-user@server.invalid's password:").unwrap();
    assert!(question.contains("server.invalid") && !question.contains("private-user"));
    assert!(
        question::parse("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nPassword:").is_none()
    );
}

#[test]
fn unavailable_runtime_disables_interaction_without_breaking_local_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("git");
    cmd.env_clear()
        .env("XDG_RUNTIME_DIR", tmp.path().join("missing"));
    let mut bridge = Bridge::start(&mut cmd, Path::new("/isolated/witty")).unwrap();
    assert_eq!(variable(&cmd, "GIT_ASKPASS"), OsStr::new("/bin/false"));
    assert_eq!(variable(&cmd, "SSH_ASKPASS"), OsStr::new("/bin/false"));
    bridge.poll(&()).unwrap();
    assert!(!bridge.prompted());
}

#[test]
fn ssh_keygen_signing_uses_the_secret_control_without_showing_the_key_path() {
    let (_temp, mut bridge, cmd) = fixture();
    let window = Window::new(Some("demo"));
    let (result, answer) = ask(
        &mut bridge,
        &cmd,
        &window,
        "Enter passphrase for \"/private/path with spaces/demo\": ",
    );
    assert!(result.is_ok());
    assert_eq!(answer.as_deref(), Some("demo"));
    assert_eq!(
        *window.seen.lock().unwrap(),
        vec![(Prompt::Secret, "SSH key passphrase".to_owned())]
    );
    assert_eq!(question::parse("Enter passphrase for \"\": "), None);
    assert_eq!(
        question::parse("Enter passphrase for \"bad\npath\": "),
        None
    );
}
