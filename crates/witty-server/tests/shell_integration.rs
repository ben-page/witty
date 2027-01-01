//! Shell integration end to end: nonce-carrying marks recorded at close,
//! re-run on reopen, profile launches (new tab, split, new window) and the
//! notices for a re-run that found no prompt and a launch that failed.

#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]
mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{
    ClientOptions, RecordingSpawner, TestClient, TestServer, active_terms, attach,
    canonical_tempdir, leaves, run_and_sync, server_with_home, shell_server, wait_marks_routed,
};
use tempfile::TempDir;
use witty_core::{SessionId, SessionRecord, SessionStore, StoreError, UnixSeconds};
use witty_protocol::{
    AttachTo, ClientMsg, LaunchCwd, LaunchPlace, LaunchSpec, SessionView, SplitDir, TerminalId,
};
use witty_server::Intervals;

/// Shell text that prints an authentic `OSC 133;A` (prompt) mark.
const MARK_A: &str = r#"printf '\033]133;A;witty=%s\033\\' "$WITTY_SHELL_INTEGRATION_NONCE""#;
/// Shell text that prints an authentic `OSC 133;C` (command start) mark.
const MARK_C: &str = r#"printf '\033]133;C;witty=%s\033\\' "$WITTY_SHELL_INTEGRATION_NONCE""#;

/// Shell text printing an `OSC 633;E` mark for `command` with `nonce_expr`.
fn mark_e(command: &str, nonce_expr: &str) -> String {
    format!(r#"printf '\033]633;E;{command};%s\033\\' "{nonce_expr}""#)
}

/// Fails the test, naming `shell`, unless it is on `PATH`.
fn require_shell(shell: &str) {
    let found = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(shell).is_file()));
    assert!(found, "this test needs {shell}, which is not installed");
}

/// Opens a second tab and returns its terminal.
fn new_tab(c: &mut TestClient) -> u64 {
    let before = c.workspace.as_ref().map_or(0, |w| w.tabs.len());
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == before + 1);
    leaves(&ws.tabs[before])[0]
}

/// Closes `t` and returns the single Recently closed record it leaves.
fn close_and_record(c: &mut TestClient, t: u64) -> SessionView {
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(t),
    });
    c.wait_until("a closed session", |c| {
        c.closed.as_ref().is_some_and(|v| !v.is_empty())
    });
    c.closed.as_ref().expect("closed")[0].clone()
}

/// Waits until `t` runs commands, proving its shell has started.
fn wait_ready(c: &mut TestClient, t: u64) {
    c.type_str(t, "echo READY-$((1+1))\n");
    c.wait_screen(t, "READY-2");
}

/// A launch spec for `command` with `env`.
fn spec(command: &[&str], env: &[(&str, &str)], cwd: LaunchCwd) -> LaunchSpec {
    let mut s = LaunchSpec::default();
    s.profile = witty_protocol::WireName::cut("Test");
    s.command = common::args(command);
    s.env = common::env_pairs(env);
    s.cwd = cwd;
    s.shell_integration = true;
    s
}

#[test]
fn marks_from_the_shell_are_recorded_at_close() {
    let (_home, server) = server_with_home(|_| {});
    let (mut c, _) = attach(&server);
    let t = new_tab(&mut c);
    let e = mark_e("sleep 30", "$WITTY_SHELL_INTEGRATION_NONCE");
    run_and_sync(&mut c, t, &format!("{MARK_A}; {e}; {MARK_C}"));
    let rec = close_and_record(&mut c, t);
    assert_eq!(rec.last_command.as_deref(), Some("sleep 30"));
}

#[test]
fn marks_without_the_nonce_are_not_rerunnable() {
    // As `cat` of a file holding marks, or a remote shell's own integration.
    let (_home, server) = server_with_home(|_| {});
    let (mut c, _) = attach(&server);
    let t = new_tab(&mut c);
    let wrong = |k: &str| format!(r"printf '\033]133;{k};witty=wrong\033\\'");
    let e = mark_e("sleep 30", "wrong");
    run_and_sync(&mut c, t, &format!("{}; {e}; {}", wrong("A"), wrong("C")));
    let rec = close_and_record(&mut c, t);
    assert_eq!(rec.last_command, None);
}

/// Records `command` (which prints `RERUN-42` and then sleeps) in a new tab,
/// closes it and returns its record.
fn record_command(c: &mut TestClient, command: &str) -> SessionView {
    let t = new_tab(c);
    c.type_str(t, &format!("{command}\n"));
    c.wait_screen(t, "RERUN-42");
    wait_marks_routed(c, t);
    let rec = close_and_record(c, t);
    assert_eq!(rec.last_command.as_deref(), Some(command));
    rec
}

/// [`record_command`] with the bash command `echo RERUN-$((40+2)); sleep 30`.
fn record_rerun_command(c: &mut TestClient) -> SessionView {
    record_command(c, "echo RERUN-$((40+2)); sleep 30")
}

/// Reopens `rec` and returns the new tab's terminal.
fn reopen(c: &mut TestClient, rec: &SessionView, rerun: bool) -> u64 {
    c.send(&ClientMsg::ReopenClosed {
        session: rec.id,
        rerun,
        launch: None,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    leaves(&ws.tabs[1])[0]
}

#[test]
fn reopen_with_rerun_types_the_command_after_the_first_prompt() {
    let (_scripts, _home, server) = shell_server("bash", &[], |_| {});
    let (mut c, _) = attach(&server);
    let rec = record_rerun_command(&mut c);
    let t = reopen(&mut c, &rec, true);
    c.wait_screen(t, "RERUN-42");
}

/// Recently closed holding one session with `command` as its last command.
struct Preloaded(String);

impl SessionStore for Preloaded {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(vec![SessionRecord {
            id: SessionId::from(1),
            cwd: None,
            title: "bash".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: Some(self.0.clone()),
            agent: None,
            profile: None,
        }])
    }

    fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A `shell` server whose Recently closed holds `command`, a client attached
/// to it, and the tab that re-runs `command`. `rc` is written to the temp
/// `HOME` first.
fn rerun_preloaded_in(
    shell: &str,
    command: &str,
    rc: &[(&str, &str)],
) -> (TempDir, TempDir, TestServer, TestClient, u64) {
    let command = command.to_owned();
    let (scripts, home, server) = shell_server(shell, rc, move |cfg| {
        cfg.store = Box::new(Preloaded(command));
    });
    let (mut c, _) = attach(&server);
    c.wait_until("the closed session", |c| {
        c.closed.as_ref().is_some_and(|v| !v.is_empty())
    });
    let rec = c.closed.as_ref().expect("closed")[0].clone();
    let t = reopen(&mut c, &rec, true);
    (scripts, home, server, c, t)
}

#[test]
fn the_preloaded_store_meets_the_store_contract() {
    use witty_core::conformance::{Retention, session_store_conformance};
    session_store_conformance(|| Preloaded("make".into()), Retention::DiscardsPreloaded);
}

/// [`rerun_preloaded_in`] for bash, with `bashrc` as its `.bashrc`.
fn rerun_preloaded(command: &str, bashrc: &str) -> (TempDir, TempDir, TestServer, TestClient, u64) {
    rerun_preloaded_in("bash", command, &[(".bashrc", bashrc)])
}

#[test]
fn a_long_command_is_rerun_in_full() {
    // Over the tty's 4095-byte line buffer: typed before the line editor
    // takes the terminal (cooked mode), the rest of the line is lost.
    let x = "x".repeat(5000);
    let command = format!("printf %s {x} | wc -c; echo DONE-$((40+2))RR");
    let (_scripts, _home, _server, mut c, t) = rerun_preloaded(&command, "");
    c.wait_screen(t, "DONE-42RR");
    let screen = c.screen_text(t);
    assert!(
        screen.lines().any(|l| l.trim() == "5000"),
        "wc saw every byte: {screen}"
    );
}

#[test]
fn a_multi_line_command_is_rerun_as_one_command_line() {
    // Typed line by line, bash would ask for the loop's next line with PS2.
    let command = "for i in 1 2\ndo echo ML-$((i*10))\ndone";
    let bashrc = "PS2='CONT> '\n";
    let (_scripts, _home, _server, mut c, t) = rerun_preloaded(command, bashrc);
    c.wait_screen(t, "ML-20");
    let screen = c.screen_text(t);
    assert!(screen.contains("ML-10"), "{screen}");
    assert!(!screen.contains("CONT> "), "ran line by line: {screen}");
}

#[test]
fn reopen_without_rerun_runs_nothing() {
    // A re-run would be typed in the turn that routes the first prompt's
    // mark: with no wait for the line editor, no timer is left to fire later.
    // That the waits themselves type nothing is the router unit test of the
    // same name (`router/rerun/harness_tests.rs`).
    let (_scripts, _home, server) = shell_server("bash", &[], |cfg| {
        cfg.intervals.editor_fallback = Duration::ZERO;
    });
    let (mut c, _) = attach(&server);
    let rec = record_rerun_command(&mut c);
    let t = reopen(&mut c, &rec, false);
    // The shell is at a prompt and its marks have reached the router; the
    // `Sync` makes the router handle them. A command typed after that
    // reaches the shell after any re-run would have.
    wait_ready(&mut c, t);
    wait_marks_routed(&mut c, t);
    c.sync();
    // Ctrl-U clears the tokens off the command line first.
    c.type_str(t, "\x15echo AFTER-$((1+1))\n");
    c.wait_screen(t, "AFTER-2");
    assert!(
        !c.screen_text(t).contains("RERUN-42"),
        "{}",
        c.screen_text(t)
    );
}

#[test]
fn rerun_is_dropped_with_a_notice_when_no_prompt_arrives() {
    // /bin/sh has no script: nothing marks its prompt.
    let (_home, server) = server_with_home(|cfg| {
        cfg.intervals.rerun_prompt = Duration::from_millis(200);
    });
    let (mut c, _) = attach(&server);
    let t = new_tab(&mut c);
    let e = mark_e("echo GONE-$((6*7))", "$WITTY_SHELL_INTEGRATION_NONCE");
    run_and_sync(&mut c, t, &format!("{MARK_A}; {e}; {MARK_C}"));
    let rec = close_and_record(&mut c, t);
    assert_eq!(rec.last_command.as_deref(), Some("echo GONE-$((6*7))"));

    let t = reopen(&mut c, &rec, true);
    c.wait_until("a notice", |c| !c.notices.is_empty());
    let notice = c.notices[0].clone();
    assert!(notice.starts_with("Did not re-run"), "{notice}");
    assert!(notice.contains("echo GONE-$((6*7))"), "{notice}");
    assert!(notice.contains("200 ms"), "names the timeout: {notice}");
    wait_ready(&mut c, t);
    assert!(
        !c.screen_text(t).contains("GONE-42"),
        "{}",
        c.screen_text(t)
    );
}

#[test]
fn launch_starts_the_profile_command_with_env_and_cwd() {
    let (_home, server) = server_with_home(|_| {});
    let (mut c, _) = attach(&server);
    let (_dir, path) = canonical_tempdir();
    c.send(&ClientMsg::Launch {
        spec: spec(
            &["sh", "-c", "echo P=$PROF; pwd; sleep 30"],
            &[("PROF", "yes")],
            LaunchCwd::Path(witty_protocol::WirePath::new(path.clone()).expect("within the cap")),
        ),
        place: LaunchPlace::NewTab,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(ws.active_tab, 1);
    let t = leaves(&ws.tabs[1])[0];
    c.wait_screen(t, "P=yes");
    c.wait_screen(t, &path);
}

#[test]
fn launch_split_places_the_terminal_and_uses_the_given_cwd() {
    let (_home, server) = server_with_home(|_| {});
    let (mut c, first) = attach(&server);
    let (_dir, path) = canonical_tempdir();
    c.send(&ClientMsg::Launch {
        spec: spec(
            &["sh", "-c", "pwd; sleep 30"],
            &[],
            LaunchCwd::Path(witty_protocol::WirePath::new(path.clone()).expect("within the cap")),
        ),
        place: LaunchPlace::Split {
            term: TerminalId::from(first),
            dir: SplitDir::Down,
        },
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 1 && leaves(&w.tabs[0]).len() == 2);
    let new = *leaves(&ws.tabs[0])
        .iter()
        .find(|t| **t != first)
        .expect("new leaf");
    c.wait_screen(new, &path);
}

#[test]
fn launch_split_of_a_terminal_the_client_does_not_own_is_refused() {
    let (spawned_tx, spawned) = crossbeam_channel::unbounded();
    let (_home, server) = server_with_home(move |cfg| {
        cfg.spawner = Arc::new(RecordingSpawner::wrapping(cfg.spawner.clone(), spawned_tx));
    });
    let (mut mine, _) = attach(&server);
    let mut other = server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        ..ClientOptions::default()
    });
    let theirs = active_terms(&other.wait_workspace(|w| !w.tabs.is_empty()))[0];
    let (_dir, path) = canonical_tempdir();
    let marker = format!("{path}/spawned");
    mine.send(&ClientMsg::Launch {
        spec: spec(
            &["sh", "-c", &format!("touch {marker}; sleep 30")],
            &[],
            LaunchCwd::Default,
        ),
        place: LaunchPlace::Split {
            term: TerminalId::from(theirs),
            dir: SplitDir::Down,
        },
    });
    // A launch the client may make, handled after the refused one.
    mine.send(&ClientMsg::Launch {
        spec: spec(
            &["sh", "-c", "echo OK-$((1+1)); sleep 30"],
            &[],
            LaunchCwd::Default,
        ),
        place: LaunchPlace::NewTab,
    });
    let ws = mine.wait_workspace(|w| w.tabs.len() == 2);
    mine.wait_screen(leaves(&ws.tabs[1])[0], "OK-2");
    assert_eq!(leaves(&ws.tabs[0]).len(), 1, "no split in its own window");
    // Both launches were handled before mine's `Synced`, and a view they
    // queued for the other window comes before its own. The router starts a
    // launch's terminal in the turn that handles it, so every spawn they
    // caused is recorded by then: the refused command was never started.
    mine.sync();
    let refused = format!("touch {marker}");
    let started: Vec<Vec<String>> = spawned.try_iter().map(|s| s.shell).collect();
    assert!(
        !started
            .iter()
            .any(|argv| argv.iter().any(|a| a.contains(&refused))),
        "the refused command was started: {started:?}"
    );
    assert!(
        started
            .iter()
            .any(|argv| argv.iter().any(|a| a.contains("OK-$((1+1))"))),
        "the allowed launch was not recorded: {started:?}"
    );
    other.sync();
    let theirs_now = other.workspace.as_ref().expect("workspace");
    assert_eq!(theirs_now.tabs.len(), 1);
    assert_eq!(
        leaves(&theirs_now.tabs[0]),
        [theirs],
        "no split in the other window"
    );
    // A second look only, not the barrier: a command started anyway may not
    // have touched its marker yet.
    assert!(
        !std::path::Path::new(&marker).exists(),
        "the refused command was started"
    );
}

#[test]
fn launch_of_a_missing_program_reports_and_ends_the_terminal() {
    let (_home, server) = server_with_home(|_| {});
    let (mut c, _) = attach(&server);
    c.send(&ClientMsg::Launch {
        spec: spec(&["/nonexistent/prog"], &[], LaunchCwd::Default),
        place: LaunchPlace::NewTab,
    });
    c.wait_until("a notice", |c| !c.notices.is_empty());
    let notice = c.notices[0].clone();
    assert!(notice.contains("/nonexistent/prog"), "{notice}");
    assert!(notice.contains("exited with status"), "{notice}");
    assert!(notice.contains("profile Test"), "{notice}");
    c.wait_workspace(|w| w.tabs.len() == 1);
}

#[test]
fn integration_setting_off_sets_no_injection_env() {
    // The script unsets WITTY_BASH_INJECT once loaded, so whether it loaded
    // is read from its own marker variable.
    let probe = "echo INJ=${WITTY_BASH_INJECT-none}/${__witty_loaded-none}";

    let (_scripts, _home, on) = shell_server("bash", &[], |_| {});
    let (mut c, t) = attach(&on);
    c.type_str(t, &format!("{probe}\n"));
    c.wait_screen(t, "INJ=none/1");

    let (_scripts2, _home2, off) =
        shell_server("bash", &[], |cfg| cfg.settings.shell_integration = false);
    let (mut c, t) = attach(&off);
    c.type_str(t, &format!("{probe}\n"));
    c.wait_screen(t, "INJ=none/none");
}

#[test]
fn new_window_attach_starts_the_launched_profile() {
    let (_home, server) = server_with_home(|_| {});
    let (_first, _) = attach(&server);
    let mut launched = server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: Some(spec(
            &["sh", "-c", "echo NW=$PROF; sleep 30"],
            &[("PROF", "yes")],
            LaunchCwd::Default,
        )),
        ..ClientOptions::default()
    });
    let ws = launched.wait_workspace(|w| !w.tabs.is_empty());
    let t = active_terms(&ws)[0];
    launched.wait_screen(t, "NW=yes");

    let mut plain = server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        ..ClientOptions::default()
    });
    let ws = plain.wait_workspace(|w| !w.tabs.is_empty());
    let t = active_terms(&ws)[0];
    plain.type_str(t, "echo SH-$((2+2))\n");
    plain.wait_screen(t, "SH-4");
}

#[test]
fn scratch_terminal_gets_the_nonce_and_records_its_command() {
    let (_home, server) = server_with_home(|_| {});
    let (mut c, _) = attach(&server);
    c.send(&ClientMsg::ToggleScratch);
    let ws = c.wait_workspace(|w| w.scratch.is_some());
    let s = common::scratch_of(&ws).expect("scratch").0;
    let e = mark_e("sleep 30", "$WITTY_SHELL_INTEGRATION_NONCE");
    run_and_sync(&mut c, s, &format!("{MARK_A}; {e}; {MARK_C}"));
    let rec = close_and_record(&mut c, s);
    assert_eq!(rec.last_command.as_deref(), Some("sleep 30"));
}

#[test]
fn new_window_attach_uses_the_profile_path_cwd() {
    let (_home, server) = server_with_home(|_| {});
    let (_dir, path) = canonical_tempdir();
    let in_path = || {
        Some(spec(
            &["sh", "-c", "pwd; sleep 30"],
            &[],
            LaunchCwd::Path(witty_protocol::WirePath::new(path.clone()).expect("within the cap")),
        ))
    };
    // `Default` with nothing detached creates the workspace.
    let mut first = server.connect_with(ClientOptions {
        launch: in_path(),
        ..ClientOptions::default()
    });
    let ws = first.wait_workspace(|w| !w.tabs.is_empty());
    first.wait_screen(active_terms(&ws)[0], &path);

    let mut second = server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: in_path(),
        ..ClientOptions::default()
    });
    let ws = second.wait_workspace(|w| !w.tabs.is_empty());
    second.wait_screen(active_terms(&ws)[0], &path);
}

#[test]
fn a_broken_first_tab_profile_leaves_its_window_open_with_a_shell() {
    let (_home, server) = server_with_home(|_| {});
    let (_first, _) = attach(&server);
    let mut c = server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: Some(spec(&["/nonexistent/prog"], &[], LaunchCwd::Default)),
        ..ClientOptions::default()
    });
    // The attach's first view holds the failing terminal.
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let failed = active_terms(&ws)[0];
    c.wait_until("a notice", |c| !c.notices.is_empty());
    let notice = c.notices[0].clone();
    assert!(notice.contains("/nonexistent/prog"), "{notice}");
    assert!(notice.contains("exited with status"), "{notice}");
    let ws = c.wait_workspace(|w| w.tabs.len() == 1 && !leaves(&w.tabs[0]).contains(&failed));
    let t = active_terms(&ws)[0];
    c.type_str(t, "echo ALIVE-$((1+1))\n");
    c.wait_screen(t, "ALIVE-2");
    assert!(!c.window_closed, "the window was closed");
}

/// What differs between shells in the re-run tests: the name, the rc files
/// that keep the shell quiet and fixed, and the arithmetic syntax.
struct ShellCase {
    name: &'static str,
    rc: &'static [(&'static str, &'static str)],
    /// A command printing `RERUN-42`, then sleeping.
    sleeper: &'static str,
    /// A command printing `wc`'s count of 5,000 bytes, then `DONE-42RR`.
    long: fn(&str) -> String,
    /// A `for` loop printing `ML-10` and `ML-20`, then a `sleep` so the command
    /// is still running when the tab is closed (the record keeps a running
    /// command only).
    multi_line: &'static str,
}

const ZSH: ShellCase = ShellCase {
    name: "zsh",
    // Any .zshrc keeps zsh's new-user wizard away.
    rc: &[(".zshrc", "PS2='CONT> '\n")],
    sleeper: "echo RERUN-$((40+2)); sleep 30",
    long: |x| format!("printf %s {x} | wc -c; echo DONE-$((40+2))RR"),
    multi_line: "for i in 1 2\ndo echo ML-$((i*10))\ndone\nsleep 30",
};

const FISH: ShellCase = ShellCase {
    name: "fish",
    rc: &[(".config/fish/config.fish", "")],
    sleeper: "echo RERUN-(math 40+2); sleep 30",
    long: |x| format!("printf %s {x} | wc -c; echo DONE-(math 40+2)RR"),
    multi_line: "for i in 1 2\necho ML-(math \"$i*10\")\nend\nsleep 30",
};

fn rerun_long(case: &ShellCase) {
    require_shell(case.name);
    let x = "x".repeat(5000);
    let (_scripts, _home, _server, mut c, t) =
        rerun_preloaded_in(case.name, &(case.long)(&x), case.rc);
    c.wait_screen(t, "DONE-42RR");
    let screen = c.screen_text(t);
    assert!(
        screen.lines().any(|l| l.trim() == "5000"),
        "wc saw every byte: {screen}"
    );
}

fn rerun_multi_line(case: &ShellCase) {
    require_shell(case.name);
    let (_scripts, _home, _server, mut c, t) =
        rerun_preloaded_in(case.name, case.multi_line, case.rc);
    c.wait_screen(t, "ML-20");
    let screen = c.screen_text(t);
    assert!(screen.contains("ML-10"), "{screen}");
    assert!(!screen.contains("CONT> "), "ran line by line: {screen}");
    // The shell reports the whole text as one command line: typed line by
    // line, the loop would be reported in pieces (or the last piece only).
    wait_marks_routed(&mut c, t);
    let rec = close_and_record(&mut c, t);
    assert_eq!(rec.last_command.as_deref(), Some(case.multi_line));
}

/// A prompt event that keeps fish from its line editor, after the prompt mark, for longer than production waits for it
/// before it types a re-run anyway.
const SLOW_EDITOR: &str = "function slow_editor --on-event fish_prompt; sleep 2.4; end\n";

/// The re-run waits for the line editor however late it is, so a loaded machine does not change what is typed (#738).
#[test]
fn fish_multi_line_command_waits_for_a_slow_line_editor() {
    let slow = Duration::from_millis(2_400);
    assert!(slow > Intervals::default().editor_fallback);
    rerun_multi_line(&ShellCase {
        rc: &[(".config/fish/config.fish", SLOW_EDITOR)],
        ..FISH
    });
}

fn rerun_after_reopen(case: &ShellCase) {
    require_shell(case.name);
    let (_scripts, _home, server) = shell_server(case.name, case.rc, |_| {});
    let (mut c, _) = attach(&server);
    let rec = record_command(&mut c, case.sleeper);
    let t = reopen(&mut c, &rec, true);
    c.wait_screen(t, "RERUN-42");
}

#[test]
fn zsh_long_command_is_rerun_in_full() {
    rerun_long(&ZSH);
}

#[test]
fn fish_long_command_is_rerun_in_full() {
    rerun_long(&FISH);
}

#[test]
fn zsh_multi_line_command_is_rerun_as_one_command_line() {
    rerun_multi_line(&ZSH);
}

#[test]
fn fish_multi_line_command_is_rerun_as_one_command_line() {
    rerun_multi_line(&FISH);
}

#[test]
fn zsh_reopen_with_rerun_types_the_command_after_the_first_prompt() {
    rerun_after_reopen(&ZSH);
}

#[test]
fn fish_reopen_with_rerun_types_the_command_after_the_first_prompt() {
    rerun_after_reopen(&FISH);
}

/// Prints `UP-1` as a terminal's shell starts and `UP-2` as a shell it started does, from an rc file of bash or zsh.
const COUNT_UP: &str = "echo UP-${UP:-1}; export UP=2\n";

/// `exec cat` in a terminal's shell is a running program. A shell `exec`ed there is not, though the first shell's
/// command never got its end mark; what that shell runs is, until it ends.
fn exec_is_seen(shell: &str, rc: &[(&str, &str)]) {
    require_shell(shell);
    let (_scripts, _home, server) = shell_server(shell, rc, |_| {});
    let (mut c, t) = attach(&server);
    c.type_str(t, "exec cat\n");
    c.wait_until("the execed cat busy", |c| c.busy.get(&t) == Some(&true));

    let t = new_tab(&mut c);
    c.type_str(t, &format!("exec {shell}\n"));
    c.wait_screen(t, "UP-2");
    c.type_str(t, "head -n 1\n");
    c.wait_until("head busy", |c| c.busy.get(&t) == Some(&true));
    c.type_str(t, "a line\n");
    c.wait_until("the new shell at its prompt", |c| {
        c.busy.get(&t) == Some(&false)
    });
}

#[test]
fn exec_is_seen_and_a_new_shell_is_not() {
    exec_is_seen("bash", &[(".bashrc", COUNT_UP)]);
}

#[test]
fn zsh_exec_is_seen_and_a_new_shell_is_not() {
    exec_is_seen("zsh", &[(".zshrc", COUNT_UP)]);
}

#[test]
fn fish_exec_is_seen_and_a_new_shell_is_not() {
    let config = "set -q UP; or set -gx UP 1\necho UP-$UP\nset UP 2\n";
    exec_is_seen("fish", &[(".config/fish/config.fish", config)]);
}

/// Waits until the terminal `t` is in `folder`, as its window shows it.
fn wait_folder(c: &mut TestClient, t: u64, folder: &str) {
    c.wait_workspace(|w| {
        let shown = w.terminals.iter().find(|v| v.id.0 == t);
        shown.and_then(|v| v.cwd.as_deref()) == Some(folder)
    });
}

/// `sh` reports no folder, and bash in it does, with the nonce that `sh` left in the environment. Its folder goes with it,
/// however it ends.
#[test]
fn the_folder_of_a_nested_shell_goes_with_it() {
    require_shell("bash");
    let (_dir, root) = canonical_tempdir();
    for sub in ["outer", "inner"] {
        std::fs::create_dir(format!("{root}/{sub}")).expect("mkdir");
    }
    let rc = "source \"$WITTY_SHELL_INTEGRATION_DIR/bash/witty.bash\"\n";
    let (_scripts, _home, server) = shell_server("sh", &[(".bashrc", rc)], |cfg| {
        cfg.host_name = witty_platform::host_name();
    });
    let (mut c, t) = attach(&server);
    c.type_str(t, &format!("cd '{root}/outer'\n"));
    wait_folder(&mut c, t, &format!("{root}/outer"));
    for end in ["exit\n", "\x04"] {
        c.type_str(t, "bash\n");
        c.type_str(t, &format!("cd '{root}/inner'\n"));
        wait_folder(&mut c, t, &format!("{root}/inner"));
        c.type_str(t, end);
        wait_folder(&mut c, t, &format!("{root}/outer"));
    }
}
