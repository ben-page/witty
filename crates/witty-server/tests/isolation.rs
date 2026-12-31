//! A panic on the router thread ends the terminal it is blamed on, not the
//! server; a panic with no terminal to blame ends everything in order. On
//! scripted terminals, but for the panic while a terminal exits, which checks
//! that no real shell outlives the server.

mod common;

use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use common::{
    GatedStore, TestServer, active_terms, attach, canonical_tempdir, leaves, osc7_report, script,
    type_reaches, welcomed, written,
};
use tempfile::TempDir;
use witty_core::{
    ContextFolder, ContextKey, ContextService, ContextSink, ContextSpawner,
    TerminalId as CoreTerminalId,
};
use witty_protocol::{
    ClientMsg, KeyCode, KeyEvent, KeyKind, MouseEvent, Pos, PosRange, SearchOutcome, SearchQuery,
    SpanKind,
};
use witty_pty::testing::ScriptedSpawner;
use witty_server::{ExitWaits, ServerConfig, ServerError};
use witty_term::TermState;
use witty_term::ports::{
    AdoptSpec, PtyError, SharedTerm, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

/// Starts scripted terminals whose `resize` panics, and whose `state` panics
/// once for the terminal whose id `panic_on_state` holds (0: none).
#[derive(Default)]
struct PanickingSpawner {
    inner: Arc<ScriptedSpawner>,
    panic_on_state: Arc<AtomicU64>,
}

impl PanickingSpawner {
    /// A server on a panicking spawner, and the scripts of its terminals.
    fn server(self) -> (TestServer, Arc<ScriptedSpawner>) {
        let scripts = Arc::clone(&self.inner);
        let (server, _) = TestServer::scripted_with(|cfg| cfg.spawner = Arc::new(self));
        (server, scripts)
    }
}

struct PanickingIo {
    inner: Box<dyn TerminalIo>,
    id: u64,
    armed: Arc<AtomicU64>,
}

impl TerminalIo for PanickingIo {
    fn shared(&self) -> &SharedTerm {
        assert!(
            self.armed
                .compare_exchange(self.id, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_err(),
            "deliberate panic in state"
        );
        self.inner.shared()
    }
    fn write(&self, bytes: Vec<u8>) {
        self.inner.write(bytes);
    }
    fn resize(&self, _state: &mut TermState, _cols: u16, _rows: u16) -> Result<(), PtyError> {
        panic!("deliberate panic in resize");
    }
    fn foreground_is_shell(&self) -> bool {
        self.inner.foreground_is_shell()
    }
    fn foreground_pid(&self) -> Option<u32> {
        self.inner.foreground_pid()
    }
    fn foreground_command(
        &self,
        pid: u32,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Option<witty_core::ForegroundCommand> {
        self.inner.foreground_command(pid, wanted)
    }
    fn shell_pid(&self) -> u32 {
        self.inner.shell_pid()
    }
    fn shell_replaced(&self) -> bool {
        self.inner.shell_replaced()
    }
    fn cwd(&self) -> Option<String> {
        self.inner.cwd()
    }
    fn cwd_is_canonical(&self) -> bool {
        self.inner.cwd_is_canonical()
    }
    fn kill(&self) {
        self.inner.kill();
    }
    fn keeper_fds(&self) -> std::io::Result<(OwnedFd, OwnedFd)> {
        self.inner.keeper_fds()
    }
}

impl PanickingSpawner {
    fn wrap(&self, id: CoreTerminalId, inner: Box<dyn TerminalIo>) -> Box<dyn TerminalIo> {
        Box::new(PanickingIo {
            inner,
            id: id.get(),
            armed: Arc::clone(&self.panic_on_state),
        })
    }
}

impl TerminalSpawner for PanickingSpawner {
    fn spawn(
        &self,
        id: CoreTerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(self.wrap(id, self.inner.spawn(id, spec, sink)?))
    }

    fn adopt(
        &self,
        id: CoreTerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(self.wrap(id, self.inner.adopt(id, spec, sink)?))
    }
}

/// Starts scripted terminals in `folder` when their spec names none, as a
/// real shell starts in the server's folder: a new terminal has a folder to
/// look up.
struct InFolder {
    inner: Arc<ScriptedSpawner>,
    folder: String,
}

impl InFolder {
    /// Configures `cfg` to start its terminals through an `InFolder` in a
    /// fresh folder, and returns their scripts and that folder.
    fn install(cfg: &mut ServerConfig) -> (Arc<ScriptedSpawner>, TempDir) {
        let (dir, folder) = canonical_tempdir();
        let inner = ScriptedSpawner::new();
        cfg.spawner = Arc::new(Self {
            inner: Arc::clone(&inner),
            folder,
        });
        (inner, dir)
    }
}

impl TerminalSpawner for InFolder {
    fn spawn(
        &self,
        id: CoreTerminalId,
        mut spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        spec.cwd.get_or_insert_with(|| self.folder.clone());
        self.inner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: CoreTerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

/// A context service that answers nothing and panics on demand: in `locate`
/// of folder `marker`, in the next `locate` once `locate_next` is armed, and
/// in every `forget` while `forget` is armed.
#[derive(Default)]
struct PanickingContext {
    marker: Option<String>,
    locate_next: Arc<AtomicBool>,
    forget: Arc<AtomicBool>,
}

impl ContextSpawner for PanickingContext {
    fn start(self: Box<Self>, _sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        self
    }
}

impl ContextService for PanickingContext {
    fn locate(&self, _key: ContextKey, folder: ContextFolder) {
        assert!(
            self.marker.as_deref() != Some(folder.logical.as_str()),
            "deliberate panic in locate of the marker folder"
        );
        assert!(
            !self.locate_next.swap(false, Ordering::SeqCst),
            "deliberate panic in the armed locate"
        );
    }
    fn refresh(&self, _terminal: CoreTerminalId) {}
    fn forget(&self, _terminal: CoreTerminalId) {
        assert!(
            !self.forget.load(Ordering::SeqCst),
            "deliberate panic in forget"
        );
    }
}

/// The pid a shell printed with `printf 'pid:%s:\n' $$`, once on `screen`.
fn printed_pid(screen: &str) -> Option<u32> {
    screen.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("pid:")?.strip_suffix(':')?;
        rest.parse().ok()
    })
}

#[test]
fn a_panic_handling_a_terminals_events_ends_that_terminal_only() {
    let (_m, marker) = canonical_tempdir();
    let (_o, other) = canonical_tempdir();
    let fake = PanickingContext {
        marker: Some(marker.clone()),
        ..PanickingContext::default()
    };
    let (server, spawner) = TestServer::scripted_with(move |cfg| cfg.context = Box::new(fake));
    let (mut c, first) = attach(&server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let last = leaves(&ws.tabs[1])[0];

    // The program outlives the kill, so an event whose lookup panics arrives
    // after the first one panicked, until it exits. One report per stage: a
    // batch keeps only its newest folder report, and so does the router's
    // pending slot until the router takes it.
    let s = script(&spawner, last);
    s.hold_kill();
    s.output(&osc7_report(&marker));
    c.wait_until("a notice", |c| !c.notices.is_empty());
    s.output(&osc7_report(&other));
    c.sync();
    s.output(&osc7_report(&marker));
    s.exit(None);
    let ws = c.wait_workspace(|w| w.tabs.len() == 1);
    assert_eq!(leaves(&ws.tabs[0]), [first]);

    // The router still serves the other tab, after every event of the
    // stopped terminal (they reached it before this `Sync`).
    type_reaches(&mut c, &spawner, first, "echo alive\n");
    assert_eq!(c.notices.len(), 1, "{:?}", c.notices);
    assert!(c.notices[0].contains("internal error"), "{:?}", c.notices);
}

#[test]
fn a_panic_with_no_terminal_to_blame_ends_everything_and_records_the_sessions() {
    let fake = PanickingContext::default();
    let arm = Arc::clone(&fake.locate_next);
    let state = tempfile::tempdir().expect("state dir");
    let mut folder = None;
    let (mut server, _) = TestServer::scripted_in(state.path(), |cfg| {
        cfg.context = Box::new(fake);
        folder = Some(InFolder::install(cfg));
    });
    let (spawner, _folder) = folder.expect("installed");
    let (mut c, t) = attach(&server);
    let (_d, dir) = canonical_tempdir();
    let name = dir.rsplit('/').next().unwrap_or_default().to_owned();
    // The shell reports no folder: the server must read it from the OS
    // before the terminal ends (an ended terminal reports none).
    script(&spawner, t).set_cwd(Some(dir.clone()));
    c.wait_workspace(|w| w.tabs[0].title == name);

    // `NewTab` names no terminal; the new terminal's lookup panics.
    arm.store(true, Ordering::SeqCst);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_eof();
    assert!(!arm.load(Ordering::SeqCst), "the panic fired");
    assert!(c.window_closed, "WindowClosed must precede the close");
    let end = server.wait_result();
    assert!(matches!(end, Err(ServerError::RouterPanicked)), "{end:?}");

    let (restarted, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = restarted.connect();
    c.wait_until("the ended session's folder", |c| {
        c.closed
            .as_ref()
            .is_some_and(|l| l.iter().any(|s| s.cwd.as_deref() == Some(dir.as_str())))
    });
}

/// A panic no terminal is blamed for stops listening before it closes the
/// windows (held in the last save, so the order shows).
#[test]
fn a_panic_that_ends_everything_stops_listening_first() {
    let fake = PanickingContext::default();
    let arm = Arc::clone(&fake.locate_next);
    let (store, gate) = GatedStore::new();
    let mut folder = None;
    let (server, _spawner) = TestServer::scripted_with(|cfg| {
        cfg.context = Box::new(fake);
        folder = Some(InFolder::install(cfg));
        cfg.store = Box::new(store);
        cfg.exit_waits = ExitWaits {
            store: Duration::from_secs(600),
            ..ExitWaits::for_tests()
        };
    });
    let _release = gate.release_on_drop();
    let (mut c, _) = attach(&server);
    arm.store(true, Ordering::SeqCst);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_eof();
    assert!(!arm.load(Ordering::SeqCst), "the panic fired");
    assert!(c.window_closed, "WindowClosed must precede the close");
    assert!(!server.sock.exists(), "still listening after WindowClosed");
    assert!(!welcomed(&server.sock));
    assert!(
        server.running(),
        "the server returned with its store closed"
    );
}

#[test]
fn a_panic_while_a_terminal_exits_ends_everything() {
    let fake = PanickingContext::default();
    let arm = Arc::clone(&fake.forget);
    let mut server = TestServer::start_with_config(move |cfg| cfg.context = Box::new(fake));
    let (mut c, first) = attach(&server);
    let (_d, dir) = canonical_tempdir();
    let name = dir.rsplit('/').next().unwrap_or_default().to_owned();
    c.type_str(first, &format!("cd {dir}\n"));
    c.wait_workspace(|w| w.tabs[0].title == name);
    c.type_str(first, "printf 'pid:%s:\\n' $$\n");
    c.wait_until("the first shell's pid", |c| {
        printed_pid(&c.screen_text(first)).is_some()
    });
    let pid = printed_pid(&c.screen_text(first)).unwrap_or_default();
    // Skipped where the platform has no liveness check yet.
    if common::CAN_CHECK_PROCESSES {
        assert!(common::process_running(pid), "shell {pid} runs");
    }
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let last = leaves(&ws.tabs[1])[0];

    // `forget` stays armed, so ending everything panics too.
    arm.store(true, Ordering::SeqCst);
    c.type_str(last, "exit\n");
    c.wait_eof();
    assert!(c.window_closed, "WindowClosed must precede the close");
    let end = server.wait_result();
    assert!(matches!(end, Err(ServerError::RouterPanicked)), "{end:?}");

    // No shell outlives the server. Polled: the kill is a signal.
    if common::CAN_CHECK_PROCESSES {
        common::poll_until(&format!("shell {pid} outlived the server"), || {
            !common::process_running(pid)
        });
    }

    // The sessions ending everything recorded before it panicked are on
    // disk, though its save effect never ran.
    let restarted = TestServer::start_with_state(&server.state);
    let mut c = restarted.connect();
    c.wait_until("the ended session's folder", |c| {
        c.closed
            .as_ref()
            .is_some_and(|l| l.iter().any(|s| s.cwd.as_deref() == Some(dir.as_str())))
    });
}

#[test]
fn a_panicking_terminal_call_ends_that_terminal_not_the_server() {
    let (server, spawner) = PanickingSpawner::default().server();
    let (mut c, first) = attach(&server);
    // A second tab, so the window survives losing the first terminal.
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);

    c.send(&ClientMsg::Resize {
        term: first.into(),
        cols: 100,
        rows: 30,
        cell_px: None,
    });
    c.wait_until("a notice", |c| !c.notices.is_empty());
    assert!(c.notices[0].contains("internal error"), "{:?}", c.notices);
    let ws = c.wait_workspace(|w| w.tabs.len() == 1);
    assert!(!active_terms(&ws).contains(&first));

    // The router still serves the client.
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t = active_terms(&ws)[0];
    type_reaches(&mut c, &spawner, t, "echo alive\n");
}

/// The request kinds that read a terminal's text.
#[derive(Clone, Copy, Debug)]
enum Query {
    SelectRange,
    Span,
    Search,
    LinkAt,
}

fn query_msg(kind: Query, term: witty_protocol::TerminalId, at: Pos) -> ClientMsg {
    match kind {
        Query::SelectRange => ClientMsg::SelectRange {
            term,
            range: PosRange::new(at, at),
            block: false,
        },
        Query::Span => ClientMsg::Span {
            term,
            request: 5,
            at,
            kind: SpanKind::Word,
            word_chars: witty_protocol::WireText::default(),
        },
        Query::Search => ClientMsg::Search {
            term,
            request: 5,
            query: SearchQuery::new(witty_protocol::WireText::cut("x"), at),
        },
        Query::LinkAt => ClientMsg::LinkAt {
            term,
            request: 5,
            at,
        },
    }
}

#[test]
fn a_panic_while_querying_still_answers_once() {
    let spawner = PanickingSpawner::default();
    let armed = Arc::clone(&spawner.panic_on_state);
    let (server, _scripts) = spawner.server();
    let (mut c, _first) = attach(&server);

    // Each request gets its own live terminal, which the panic ends. The
    // first tab keeps the window alive.
    for kind in [
        Query::SelectRange,
        Query::Span,
        Query::Search,
        Query::LinkAt,
    ] {
        c.send(&ClientMsg::NewTab { cwd_from: None });
        let ws = c.wait_workspace(|w| w.tabs.len() == 2);
        let t = active_terms(&ws)[0];
        let term = witty_protocol::TerminalId::from(t);
        c.wait_until("the first update", |c| c.row_starts.contains_key(&t));
        let at = c.row_starts[&t][0];
        // The router handles messages in order, so this answer proves it has
        // finished syncing the new tab (its own `state()` calls) before the
        // panic is armed; the armed panic is also keyed to this terminal.
        c.selected = None;
        c.send(&query_msg(Query::SelectRange, term, at));
        c.wait_until("a barrier answer", |c| c.selected.is_some());

        let notices = c.notices.len();
        c.selected = None;
        c.spans.clear();
        c.searches.clear();
        c.links.clear();
        armed.store(t, Ordering::SeqCst);
        c.send(&query_msg(kind, term, at));
        c.wait_until("an answer", |c| {
            c.selected.is_some()
                || !c.spans.is_empty()
                || !c.searches.is_empty()
                || !c.links.is_empty()
        });
        assert_eq!(
            armed.load(Ordering::SeqCst),
            0,
            "the panic fired ({kind:?})"
        );
        c.wait_until("a notice", |c| c.notices.len() > notices);
        assert!(
            c.notices[notices].contains("internal error"),
            "{:?}",
            c.notices
        );
        c.wait_workspace(|w| w.tabs.len() == 1);
        // Exactly one answer, and an empty one.
        match kind {
            Query::SelectRange => assert_eq!(c.selected.as_deref(), Some("")),
            Query::Span => assert_eq!(c.spans, [(5, None)]),
            Query::Search => assert_eq!(c.searches, [(5, SearchOutcome::Gone)]),
            Query::LinkAt => assert_eq!(c.links, [(5, None)]),
        }
        assert_eq!(
            usize::from(c.selected.is_some()) + c.spans.len() + c.searches.len() + c.links.len(),
            1,
            "{kind:?}"
        );
    }
}

/// What reached each terminal is read from its script.
#[test]
fn input_for_another_windows_terminal_is_ignored() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, a_term) = attach(&server);
    let (mut b, b_term) = attach(&server);
    assert_ne!(a_term, b_term);
    // b's terminal reports focus and the mouse, so a focus report or a
    // mouse event would be written too.
    script(&spawner, b_term).output(b"\x1b[?1004h\x1b[?1000h\x1b[?1006h");
    b.sync();

    let mut event = KeyEvent::new(KeyCode::Char('x'), KeyKind::Press);
    event.text = witty_protocol::WireText::cut("x");
    for t in [b_term, 9999] {
        let term = witty_protocol::TerminalId::from(t);
        a.send(&ClientMsg::Key {
            term,
            event: event.clone(),
        });
        a.send(&ClientMsg::Text {
            term,
            text: witty_protocol::WireText::try_new("yy".to_owned()).expect("within the cap"),
        });
        a.send(&ClientMsg::Paste {
            term,
            text: witty_protocol::WireText::try_new("zz".to_owned()).expect("within the cap"),
        });
        a.send(&ClientMsg::FocusReport {
            term,
            focused: true,
        });
        a.send(&ClientMsg::Mouse {
            term,
            event: MouseEvent::default(),
        });
    }
    // The server is still up, and still types into a's own terminal; every
    // message above was handled before a's `Synced`.
    type_reaches(&mut a, &spawner, a_term, "alive\n");
    assert_eq!(written(&spawner, b_term), "", "a reached b's terminal");
}

#[test]
fn queries_for_another_windows_terminal_answer_empty() {
    let (server, _spawner) = TestServer::scripted();
    let (mut a, _a_term) = attach(&server);
    let (mut b, b_term) = attach(&server);
    b.wait_until("b's first update", |c| c.row_starts.contains_key(&b_term));
    let at = b.row_starts[&b_term][0];
    let range = PosRange::new(at, at);
    for t in [b_term, 9999] {
        let term = witty_protocol::TerminalId::from(t);
        a.selected = None;
        a.spans.clear();
        a.searches.clear();
        a.links.clear();
        a.send(&ClientMsg::SelectRange {
            term,
            range,
            block: false,
        });
        a.send(&ClientMsg::Span {
            term,
            request: 11,
            at,
            kind: SpanKind::Word,
            word_chars: witty_protocol::WireText::default(),
        });
        a.send(&ClientMsg::Search {
            term,
            request: 12,
            query: SearchQuery::new(witty_protocol::WireText::cut("x"), at),
        });
        a.send(&ClientMsg::LinkAt {
            term,
            request: 13,
            at,
        });
        a.wait_until("four answers", |c| {
            c.selected.is_some()
                && !c.spans.is_empty()
                && !c.searches.is_empty()
                && !c.links.is_empty()
        });
        assert_eq!(a.selected.as_deref(), Some(""));
        assert_eq!(a.spans, [(11, None)]);
        assert_eq!(a.searches, [(12, SearchOutcome::Gone)]);
        assert_eq!(a.links, [(13, None)]);
    }
}

#[test]
#[should_panic(expected = "deliberate panic in resize")]
fn the_panicking_resize_violates_the_terminal_contract() {
    let spawner = PanickingSpawner::default();
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.inner));
}

#[test]
fn in_folder_terminal_contract() {
    let (_dir, folder) = canonical_tempdir();
    let spawner = InFolder {
        inner: ScriptedSpawner::new(),
        folder,
    };
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.inner));
}

#[test]
fn the_unarmed_fixture_meets_the_silent_context_service_contract() {
    witty_core::conformance::silent_context_service_conformance(PanickingContext::default());
}

#[test]
#[should_panic(expected = "deliberate panic in forget")]
fn the_context_service_contract_reaches_the_armed_forget() {
    let fault = PanickingContext::default();
    fault.forget.store(true, Ordering::SeqCst);
    witty_core::conformance::silent_context_service_conformance(fault);
}
