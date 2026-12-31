//! Helpers shared by the end-to-end tests: a recording spawner, the kitty keyboard child, a server on a
//! real shell with shell integration, and the scripted terminals' helpers.

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use witty_protocol::{ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, TerminalId};
use witty_pty::PtySpawner;
use witty_pty::testing::{ScriptedSpawner, TerminalScript};
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use tempfile::TempDir;
use witty_server::ServerConfig;

use super::{HomeSpawner, LIVENESS, TestClient, TestServer};

/// The limits [`git_reader`] sets, for the reader and then for the server's own wait on it.
const GIT_READ: Duration = Duration::from_secs(60);
const GIT_SERVER_WAIT: Duration = Duration::from_secs(65);
/// How long a test waits for Git's answer: longer than both limits [`git_reader`] sets, so a slow read
/// reports what the server said.
pub const GIT_WAIT: Duration = Duration::from_secs(70);

/// A real Git reader for `cfg`, with time limits a loaded machine does not reach. One read starts many
/// processes, and the limits a user gets (10 s) have run out while other builds were running.
pub fn git_reader(cfg: &mut ServerConfig, env: Vec<(OsString, OsString)>) -> witty_git::Git {
    cfg.intervals.git_read = GIT_SERVER_WAIT;
    witty_git::Git::new(env).with_read_limit(GIT_READ)
}

/// Sends each [`SpawnSpec`] before starting its terminal. Taking over a running program records no start.
pub struct RecordingSpawner {
    inner: Arc<dyn TerminalSpawner>,
    specs: Sender<SpawnSpec>,
}

impl RecordingSpawner {
    /// Records into `specs` and starts terminals on real PTYs.
    pub fn new(specs: Sender<SpawnSpec>) -> Self {
        Self::wrapping(Arc::new(PtySpawner), specs)
    }

    /// Records into `specs` and starts terminals with `inner`.
    pub fn wrapping(inner: Arc<dyn TerminalSpawner>, specs: Sender<SpawnSpec>) -> Self {
        Self { inner, specs }
    }
}

impl TerminalSpawner for RecordingSpawner {
    fn spawn(
        &self,
        id: witty_core::TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let _ = self.specs.send(spec.clone());
        self.inner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: witty_core::TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

/// Runs a child that turns the kitty protocol on (`CSI > 1 u`), asks for its flags and DA1, then
/// prints what it reads from the terminal as `got:<bytes>` after reading one key.
const KITTY_CHILD: &str = "stty raw -echo; printf '\\033[>1u\\033[?u\\033[c'; printf 'rdy%s\\n' 1; \
                     dd bs=1 count=@N 2>/dev/null | od -An -c | tr -d ' \\n' | sed 's/^/got:/'; echo; printf 'end%s\\n' 1";

fn shift_enter(term: u64) -> ClientMsg {
    let mut event = KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press);
    event.mods = 1;
    ClientMsg::Key {
        term: TerminalId::from(term),
        event,
    }
}

/// Starts the kitty child in `term`, sends Shift+Enter once it reads, and returns the screen text
/// after `end1`. `replies` is how many bytes the child reads (the terminal's replies plus the key).
pub fn run_kitty_child(c: &mut TestClient, term: u64, replies: usize) -> String {
    run_kitty_key(c, term, replies, &shift_enter(term))
}

/// Sends a key after the foreground program has negotiated its keyboard protocol.
pub fn run_kitty_key(c: &mut TestClient, term: u64, replies: usize, key: &ClientMsg) -> String {
    let script = KITTY_CHILD.replace("@N", &replies.to_string());
    c.type_str(term, &format!("{script}\n"));
    c.wait_screen(term, "rdy1");
    c.send(key);
    c.wait_screen(term, "end1");
    c.screen_text(term)
}

/// A temp `HOME` (so a shell reads and writes none of the user's files) and a server on real shells configured
/// by `tweak` whose terminals get it. Bind them in this order so the server ends first: a terminal started
/// without `HOME` (the harness's teardown attach) would fail.
pub fn server_with_home(tweak: impl FnOnce(&mut ServerConfig)) -> (TempDir, TestServer) {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().to_path_buf();
    let server = TestServer::start_with_config(move |cfg| {
        cfg.spawner = Arc::new(HomeSpawner { home: path });
        tweak(cfg);
    });
    (home, server)
}

/// The scripts dir, a temp `HOME` and a server running `shell` with shell integration installed into that dir
/// (a plain `bash`, `zsh` or `fish` gets it injected), configured by `tweak` ([`server_with_home`]). Each
/// `(name, text)` of `rc` is written to the temp `HOME` before the server starts a terminal. Bind the result in
/// this order, as for [`server_with_home`].
///
/// A re-run waits for the shell's prompt and for its line editor (bracketed paste) as long as the test does. A loaded
/// machine can take longer than production's `Intervals::editor_fallback` from the one to the other; the command is
/// then typed line by line, as for a shell with no line editor, and what is typed next can wait unseen (#738).
pub fn shell_server(
    shell: &str,
    rc: &[(&str, &str)],
    tweak: impl FnOnce(&mut ServerConfig),
) -> (TempDir, TempDir, TestServer) {
    let scripts = tempfile::tempdir().expect("scripts");
    let dir = witty_pty::install_shell_integration(&scripts.path().join("si")).expect("install");
    let shell = shell.to_owned();
    let (home, server) = server_with_home(move |cfg| {
        cfg.settings.shell = vec![shell];
        cfg.integration_dir = Some(dir);
        cfg.intervals.rerun_prompt = LIVENESS;
        cfg.intervals.editor_fallback = LIVENESS;
        tweak(cfg);
    });
    for (name, text) in rc {
        let path = home.path().join(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("rc dir");
        std::fs::write(path, text).expect("write rc");
    }
    (scripts, home, server)
}

/// Runs `line` in `t`, then waits for a sentinel printed after it and for the
/// marks to be routed ([`wait_marks_routed`]): the sentinel alone only proves
/// the screen has it, and the screen can lead the marks.
pub fn run_and_sync(c: &mut TestClient, t: u64, line: &str) {
    c.type_str(t, &format!("{line}; echo SYNC-$((20+3))\n"));
    c.wait_screen(t, "SYNC-23");
    wait_marks_routed(c, t);
}

/// Waits until every mark the shell printed before this call has reached the
/// router. The screen can lead the marks: the reader parses each read of a
/// batch at once but routes the batch's marks only after its last read, and a
/// screen push can come in between. Typed text (no newline) is echoed as new
/// output, by the tty to a command that reads no input (the tests' `sleep`) or
/// by the line editor at a prompt.
///
/// One echo is not enough: it can be read in the same batch as the marks. The
/// session pushes a terminal only while it is pending, and the pending set is
/// filled from dirty marks that `damaged` sets after `route`. So a push that
/// shows the second token, typed once the first was seen, needs a batch that
/// started after that sighting; its `damaged` follows its `route`, and an
/// earlier batch's marks were routed before it. This relies on that push rule
/// (witty-server session.rs pending and dirty marks; witty-pty feed.rs `route`
/// before `damaged`): revisit it if either changes.
pub fn wait_marks_routed(c: &mut TestClient, t: u64) {
    for token in ["ECHO-SYNC-A", "ECHO-SYNC-B"] {
        c.type_str(t, token);
        c.wait_screen(t, token);
    }
}

/// The script of terminal `t`, which `spawner` started.
pub fn script(spawner: &ScriptedSpawner, t: u64) -> TerminalScript {
    spawner
        .terminal(witty_core::TerminalId::from(t))
        .expect("a scripted terminal")
}

/// What the server wrote to scripted terminal `t` since the last look.
pub fn written(spawner: &ScriptedSpawner, t: u64) -> String {
    String::from_utf8(script(spawner, t).take_written()).expect("utf-8 input")
}

/// Types `line` into scripted terminal `t` through `c` and checks that the terminal got it, and nothing else
/// since the last look.
pub fn type_reaches(c: &mut TestClient, spawner: &ScriptedSpawner, t: u64, line: &str) {
    c.type_str(t, line);
    c.sync();
    assert_eq!(written(spawner, t), line, "input to terminal {t}");
}

/// Prints `tag` in scripted terminal `t` and waits until `c` shows it. A session pushes its terminals in the
/// order they changed, so every update `c` was due before the print has arrived by then.
pub fn print_and_wait(c: &mut TestClient, spawner: &ScriptedSpawner, t: u64, tag: &str) {
    script(spawner, t).output(tag.as_bytes());
    c.wait_screen(t, tag);
}

/// A foreground process no real pid names: set on a script, a program runs in its terminal.
pub const PROGRAM: u32 = u32::MAX;

/// The spec scripted terminal `t` was started with (the latest, if its id was spawned twice).
pub fn spec_of(spawner: &ScriptedSpawner, t: u64) -> SpawnSpec {
    spawner
        .specs()
        .into_iter()
        .rev()
        .find(|(id, _)| id.get() == t)
        .map(|(_, spec)| spec)
        .expect("the terminal was started")
}

/// The folder scripted terminal `t` was started in.
pub fn cwd_of(spawner: &ScriptedSpawner, t: u64) -> Option<String> {
    spec_of(spawner, t).cwd
}
