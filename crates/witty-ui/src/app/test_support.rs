//! A [`ClientApp`] for unit tests, so the window's routing (pointer, keys,
//! drags) is tested through its real methods instead of reimplementations.
//!
//! [`ClientApp::for_test`] builds the app with no window, renderer, socket,
//! thread or config file, with the window's one headless constructor
//! (`headless`, which the benches' window is built with too): the server
//! connection is live and ready over an in-memory
//! [`Connection::pair`], the settings port is the fake [`TestPort`], the cell
//! size is the fixed [`CELL_PX`] at one pixel per point. The app runs its
//! production `send`, `drain` and `handle`: [`ClientApp::peer`] is the
//! server's end, [`ClientApp::take_sent`] reads what reached it, and
//! [`ClientApp::take_saved`] what the port was given.
//! [`ClientApp::for_test_offline`] is the same app with no connection (a
//! failed connect): nothing it sends reaches anyone. [`ClientApp::deliver`]
//! takes a server message as `drain` would; [`ClientApp::await_connect`]
//! waits for a background connect and takes it up as a frame does.
//!
//! A test lays out a workspace with [`ClientApp::show`] (taken as a server
//! view is, so terminals it lacks are forgotten; the real layout code fills
//! the mirror's geometry for [`AREA`]; a frame lays it out again in the
//! space the chrome leaves) and adds terminals with [`ClientApp::add_term`].
//! A test reads a position after a frame has laid the window out
//! ([`ClientApp::settle`] after `show`), not from `show`'s layout.
//! [`ClientApp::reload_file`] queues a reload of the config file as the
//! watcher does. The link worker runs inline over a [`FakeFiles`] that
//! knows no file; [`ClientApp::flush_worker`] applies its ready replies.
//!
//! Saving the scratch terminal's height starts a thread: a test that drags
//! the scratch terminal's edge should not change its height.
//!
//! The children hold the rest, and the parent re-exports what the window's tests name:
//! - `fakes`: the recording `Desktop`, the table-backed `FileReader` and the client-state stores.
//! - `frame`: running a frame (`FrameIn`, [`ClientApp::frame`]) and reading its output.
//! - `pointer`: the press, release and move helpers, each one frame.

use std::sync::Arc;
use std::time::Duration;

use egui::{LayerId, Rect, pos2};
use witty_config::{FileRead, Loaded, SettingEdit, SettingValue, Settings};
use witty_protocol::{ClientMsg, SplitDir, TerminalId, WorkspaceView};

use super::headless::Parts;
use super::{ClientApp, Server};
use crate::conn::{Connection, Peer};
pub(super) use crate::mirror::test_views::{split, tabs, term, term_view, with_scratch};
use crate::settings_port::fake::TestPort;
use crate::term_view::TermView;

mod fakes;
mod frame;
mod pointer;

pub(super) use fakes::{DesktopCall, FakeDesktop, FakeFiles, NoStore, SavesTo};
use frame::settled_ctx;
pub(super) use frame::{
    FrameIn, button, button_in, callback_rects, dialog_rect, frame_instant, settled, shapes, shown,
    text, window,
};

/// The pane area every test app lays out: 1200 × 800 points at the origin.
pub(super) const AREA: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 800.0));

/// The cell size in physical pixels (one pixel per point).
pub(super) const CELL_PX: (f32, f32) = (8.0, 16.0);

impl ClientApp {
    /// The app's settings port, as the test feeds it: what is sent arrives
    /// as the writer's reads do, at the next `reload_settings`. `stop` is
    /// the writer going away.
    pub(super) fn feed_settings(&mut self) -> TestPort {
        self.test_port()
    }

    /// The fake settings port the app was given: the reads it is fed
    /// ([`Self::reload_file`]) and the saves it was given. Panics once the
    /// window let the port go (`writer_gone`): keep a clone first.
    pub(super) fn test_port(&self) -> TestPort {
        self.settings
            .port()
            .and_then(|p| (p as &dyn std::any::Any).downcast_ref::<TestPort>())
            .cloned()
            .expect("the test app's settings port")
    }

    /// An app with no workspace yet, live and ready over an in-memory pair;
    /// see the module docs for what it lacks.
    pub(super) fn for_test() -> Self {
        let (conn, peer) = Connection::pair();
        peer.ready(witty_protocol::PROTO_VERSION);
        let mut app = Self::for_test_offline();
        app.server = Server::Live(conn);
        app
    }

    /// [`Self::for_test`] with no connection: the server connection failed,
    /// so nothing sent reaches anyone and the window is not live. Built with
    /// the window's one headless constructor (`headless`), as the benches'
    /// window is, with egui's default fonts and style.
    pub(super) fn for_test_offline() -> Self {
        Self::from_parts(Parts {
            ctx: settled_ctx(),
            settings: Settings::default(),
            settings_port: Box::new(TestPort::default()),
            server: Server::Failed(String::new()),
            connect: Arc::new(|_| Ok(Connection::pair().0)),
            files: FakeFiles::with(&[]),
            desktop: Arc::new(FakeDesktop::default()),
            link_worker: super::link_worker::LinkWorker::inline(
                FakeFiles::with(&[]),
                Arc::new(FakeDesktop::default()),
            ),
            client_state_store: Arc::new(NoStore),
            system_fonts: crate::system_fonts::SystemFonts::none(),
            cell_px: CELL_PX,
        })
    }

    /// Terminals 1 and 2 side by side with 80 × 24 screens (terminals 3 and
    /// 99, which a later view may bring in, have screens too), the keyboard
    /// on terminal 1. One key frame has run, so the terminal area holds
    /// egui's focus and the input method may run.
    pub(super) fn keyboard_on_1() -> Self {
        let mut app = Self::for_test();
        app.show(split(witty_protocol::SplitDir::Right, term(1), term(2)));
        for n in [1, 2, 3, 99] {
            app.add_term(term(n), term_view(80, 24, 0, 0));
        }
        app.mirror.focus(term(1));
        app.frame(Vec::new());
        app
    }

    /// Shows `ws` (its active tab and shown scratch terminal) as a view from
    /// the server would ([`ClientApp::set_workspace`]), laid out in [`AREA`]
    /// by the real layout code.
    pub(super) fn show(&mut self, ws: WorkspaceView) {
        self.set_workspace(ws);
        self.relayout();
    }

    /// Lays the geometry out again (after opening a panel or a drag).
    pub(super) fn relayout(&mut self) {
        self.layout_geometry(AREA);
    }

    /// Adds (or replaces) `term`'s screen.
    pub(super) fn add_term(&mut self, term: TerminalId, v: TermView) {
        self.mirror.adopt_term(term, v);
    }

    /// Opens `term`'s activity panel (the real toggle) and lays out again.
    pub(super) fn open_panel(&mut self, term: TerminalId) {
        self.toggle_activity_panel(term);
        self.relayout();
    }

    /// `term`'s activity panel rect; panics if it is not open.
    pub(super) fn panel_rect(&self, term: TerminalId) -> Rect {
        self.mirror
            .panels()
            .iter()
            .find(|(t, _)| *t == term)
            .map(|(_, r)| *r)
            .expect("the panel is open")
    }

    /// `term`'s `(grid rect, whole pane rect)`; panics if it has no pane.
    pub(super) fn pane_rects(&self, term: TerminalId) -> (Rect, Rect) {
        self.mirror
            .pane(term)
            .map(|p| (p.grid, p.outer))
            .expect("the terminal has a pane")
    }

    /// Where `term`'s pane draws its grid ([`ClientApp::drawn`]): the grid
    /// rect, or bottom-left in it for a screen not at the pane's size (as
    /// most tests' screens are); panics if it has no pane.
    pub(super) fn drawn_grid(&self, term: TerminalId) -> Rect {
        self.drawn_of(term).expect("the terminal has a pane")
    }

    /// Queues `settings` as the writer does after a good reload of the
    /// config file.
    pub(super) fn reload_file(&self, settings: Settings) {
        self.test_port()
            .send(FileRead::Reload(Loaded::new(settings, Vec::new())));
    }

    /// The server's end of the app's in-memory connection. Panics when the
    /// the connection is not live over one ([`Self::for_test_offline`]).
    pub(super) fn peer(&self) -> Peer {
        match &self.server {
            Server::Live(c) => c.peer().expect("an in-memory connection"),
            _ => panic!("the test app has no connection"),
        }
    }

    /// A reconnect as the window makes one: `reset` onto a new in-memory
    /// connection, taken up (`poll_server`) and welcomed. Returns the new
    /// server's end; the old one keeps only what reached it before.
    pub(super) fn reconnect(&mut self) -> Peer {
        let (conn, peer) = Connection::pair();
        self.reset(super::connection::connected(conn));
        self.poll_server();
        peer.ready(witty_protocol::PROTO_VERSION);
        peer
    }

    /// [`Self::for_test`] with its connection still connecting: live (what
    /// is sent is queued for the server), but not welcomed yet.
    pub(super) fn for_test_connecting() -> Self {
        let mut app = Self::for_test_offline();
        app.server = Server::Live(Connection::pair().0);
        app
    }

    /// Waits for the background connect (`restart`, `restart_server`) to
    /// answer, then takes it up as a frame does (`poll_server`). No sleep: it
    /// waits on the connect's own channel, for at most ten seconds.
    pub(super) fn await_connect(&mut self) {
        if let Server::Connecting(rx) = &self.server {
            let mut ready = crossbeam_channel::Select::new();
            ready.recv(rx);
            ready
                .ready_timeout(Duration::from_secs(10))
                .expect("the connect thread answers");
        }
        self.poll_server();
    }

    /// Takes `msg` from the server as `logic` does, before this frame's keys,
    /// commands and dialogs: the server's end sends it ([`Peer::deliver`])
    /// and the window's `drain` takes it. Panics with no connection.
    pub(super) fn deliver(&mut self, msg: witty_protocol::ServerMsg) {
        self.peer().deliver(msg);
        self.drain();
    }

    /// Terminals 1 and 2 side by side, the keyboard on terminal 1, the app
    /// draining `tap` (a clone: the test keeps `tap` to queue records). One
    /// key frame has run.
    pub(super) fn with_key_tap(tap: &crate::key_tags::FakeTap) -> Self {
        let mut app = Self::for_test();
        app.set_key_tap(Box::new(tap.clone()));
        app.show(split(SplitDir::Right, term(1), term(2)));
        app.add_term(term(1), term_view(80, 24, 100, 0));
        app.add_term(term(2), term_view(80, 24, 100, 0));
        app.mirror.focus(term(1));
        app.frame(Vec::new());
        app
    }

    /// Applies every reply the (inline) link worker has ready.
    pub(super) fn flush_worker(&mut self) {
        self.drain_link_worker();
    }

    /// The messages that reached the server's end since the last call;
    /// none with no connection.
    pub(super) fn take_sent(&self) -> Vec<ClientMsg> {
        match &self.server {
            Server::Live(c) => c.peer().map_or_else(Vec::new, |p| p.sent()),
            _ => Vec::new(),
        }
    }

    /// The edit the settings catalogue makes for `key` set to `value`: what
    /// a menu or a drag queues for the config file.
    pub(super) fn catalogue_edit(key: &str, value: &SettingValue) -> SettingEdit {
        witty_config::entry(key)
            .expect("a catalogue key")
            .edit(value)
    }

    /// The settings queued for the config file since the last call.
    pub(super) fn take_saved(&self) -> Vec<SettingEdit> {
        self.test_port().take_saved()
    }
}

// The module is test-only already.
mod tests {
    use super::*;

    #[test]
    fn a_test_app_is_settled_over_the_panes_layer() {
        let mut app = ClientApp::for_test();
        let mid = AREA.center();
        assert_eq!(app.ctx.layer_id_at(mid), Some(LayerId::background()));
        assert_eq!(app.pass(0.0, |_, _| {}), Duration::MAX);
        app.hover(1.0, Some(mid));
        assert_eq!(app.pass(1.0, |_, _| {}), Duration::MAX);
        assert_eq!(app.ctx.input(|i| i.pointer.hover_pos()), Some(mid));
    }
}

/// `app.connect` answers each connect with what `next` makes, recording each request's attach and start.
pub(super) fn connects_to(
    app: &mut ClientApp,
    next: impl Fn() -> Connection + Send + Sync + 'static,
) -> Arc<std::sync::Mutex<Vec<(witty_protocol::AttachTo, crate::conn::ServerStart)>>> {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = Arc::clone(&asked);
    app.connect = Arc::new(move |req: crate::conn::ConnectRequest| {
        record.lock().unwrap().push((req.attach, req.start));
        Ok(next())
    });
    asked
}
