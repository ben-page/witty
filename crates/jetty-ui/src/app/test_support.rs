//! A [`ClientApp`] for unit tests, so the window's routing (pointer, keys,
//! drags) is tested through its real methods instead of reimplementations.
//!
//! [`ClientApp::for_test`] builds the app with no window, renderer, socket,
//! thread or config file: the server connection is live and ready over an in-memory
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
//! A test runs the window's frames with [`ClientApp::frame`], the one way
//! to run a frame: egui runs a pass of a [`FrameIn`] (its events, when it
//! runs, the window's size and focus, shown or hidden) and the window's own
//! frame functions run in it, as eframe runs them (`logic_frame`, then
//! `ui_frame` when shown), with no render state. The frame's time (`now`)
//! is egui's clock for the pass ([`frame_instant`]), never the wall clock.
//! [`ClientApp::frame_then`] also draws over the frame, as a popup drawn
//! later would.
//! [`ClientApp::settle`] runs a frame and drops what a window's first frames
//! send.
//!
//! A test lays out a workspace with [`ClientApp::show`] (taken as a server
//! view is, so terminals it lacks are forgotten; the real layout code fills
//! the mirror's geometry for [`AREA`]; a frame lays it out again in the
//! space the chrome leaves), adds terminals with [`ClientApp::add_term`],
//! and drives the pointer with [`ClientApp::press_at`], [`ClientApp::move_to`]
//! and [`ClientApp::release_at`], each one frame ([`ClientApp::frame`]) of
//! the window, so the press meets what the frame draws (the tab bar, panels,
//! widgets). A test reads a position after a frame has laid the window out
//! ([`ClientApp::settle`] after `show`), not from `show`'s layout. The egui
//! context has run two passes over [`AREA`], so `layer_id_at` finds the
//! panes' (background) layer there, as in a drawn window, and egui asks
//! for no repaint of its own. [`ClientApp::pass`] and
//! [`ClientApp::pass_in`] run one egui pass around one piece of drawing code
//! (not a frame) and return the repaint it asked for or egui's output;
//! [`ClientApp::hover`] moves the pointer between frames.
//! [`ClientApp::show_dialog`] runs window frames with the open dialog.
//! [`ClientApp::reload_file`] queues a reload of the config file as the
//! watcher does.
//!
//! Every pointer helper runs its frame a second after the last pass (as
//! [`FrameIn::new`] does), so repeated presses on one spot are separate
//! clicks, not a double click; a test that wants a multi-click runs its
//! frames with [`FrameIn::after`]. [`ClientApp::pass`] and
//! [`ClientApp::hover`] take their own time, which must stay ahead of it.
//! [`ClientApp::lose_release`] alone is an egui pass, not a frame: the
//! release the window lost.
//!
//! [`ClientApp::hover_with`] runs a frame with modifiers held (Ctrl arms a
//! link) and returns the cursor it set; [`ClientApp::press_with`] and
//! [`ClientApp::release_with`] press and release with modifiers held. The link worker runs inline over a
//! [`FakeFiles`] that knows no file; [`ClientApp::flush_worker`] applies its
//! ready replies.
//!
//! Saving the scratch terminal's height starts a thread: a test that drags
//! the scratch terminal's edge should not change its height.

use std::io;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use egui::{
    Event, FullOutput, Galley, LayerId, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, pos2,
};
use jetty_config::{FileRead, Loaded, SettingEdit, SettingValue, Settings};
use jetty_core::{ClientState, ClientStateStore, StoreError};
use jetty_platform::{Desktop, DesktopApp, ShellEditor};
use jetty_preview::{FileFacts, FileHead, FileReader, PreviewError};
use jetty_protocol::{AttachTo, ClientEnv, ClientMsg, SplitDir, TerminalId, WorkspaceView};

use super::dialog_frame::modal_id;
use super::{
    ClientApp, Dialog, ProfileState, RenderChanges, ScratchUi, Server, ShotState, empty_window,
    load_bindings, raise, toggle_only, windows, workspaces,
};
use crate::conn::{Connection, Peer};
pub(super) use crate::mirror::test_views::{split, tabs, term, term_view, with_scratch};
use crate::new_button::NewShortcuts;
use crate::settings_port::fake::TestPort;
use crate::settings_state::SettingsState;
use crate::term_view::TermView;
use crate::test_events as events;

/// The pane area every test app lays out: 1200 × 800 points at the origin.
pub(super) const AREA: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 800.0));

/// The cell size in physical pixels (one pixel per point).
pub(super) const CELL_PX: (f32, f32) = (8.0, 16.0);

/// One call to the recording [`FakeDesktop`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DesktopCall {
    /// `open_url`.
    Url(String),
    /// `open_path`.
    Path(std::path::PathBuf),
    /// `spawn_detached`.
    Spawn(Vec<String>),
    /// `default_app`, with the MIME type asked about.
    DefaultApp(String),
    /// `file_type`, with the path asked about.
    FileType(std::path::PathBuf),
    /// `login_shell_editor`.
    LoginEditor,
}

/// A [`Desktop`] that records its calls instead of opening anything.
///
/// `fail` makes `open_url`, `open_path` and `spawn_detached` return an error (a `NotFound` with that text);
/// `apps` answers `default_app` by MIME type, and `file_types` answers `file_type` by path (`None`
/// otherwise, as with no `xdg-mime`). Clones share the same record.
#[derive(Clone, Default)]
pub(super) struct FakeDesktop {
    /// Every call, in order.
    pub(super) calls: Arc<Mutex<Vec<DesktopCall>>>,
    /// The error text to fail with, if any.
    pub(super) fail: Arc<Mutex<Option<String>>>,
    /// The default app for each MIME type.
    pub(super) apps: Arc<Mutex<Vec<(String, DesktopApp)>>>,
    /// The desktop's type for each path.
    pub(super) file_types: Arc<Mutex<Vec<(String, String)>>>,
    /// What the login shell sets `$VISUAL` and `$EDITOR` to; `None`: no answer.
    pub(super) login_editor: Arc<Mutex<Option<ShellEditor>>>,
}

impl FakeDesktop {
    /// Records `call`, then fails if told to.
    fn record(&self, call: DesktopCall) -> io::Result<()> {
        self.calls.lock().expect("calls lock").push(call);
        match self.fail.lock().expect("fail lock").as_deref() {
            Some(text) => Err(io::Error::new(io::ErrorKind::NotFound, text.to_owned())),
            None => Ok(()),
        }
    }

    /// The calls so far.
    pub(super) fn calls(&self) -> Vec<DesktopCall> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl Desktop for FakeDesktop {
    fn open_url(&self, url: &str) -> io::Result<()> {
        self.record(DesktopCall::Url(url.to_owned()))
    }

    fn open_path(&self, path: &Path) -> io::Result<()> {
        self.record(DesktopCall::Path(path.to_owned()))
    }

    fn spawn_detached(&self, argv: &[String]) -> io::Result<()> {
        self.record(DesktopCall::Spawn(argv.to_vec()))
    }

    fn default_app(&self, mime: &str) -> Option<DesktopApp> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(DesktopCall::DefaultApp(mime.to_owned()));
        let apps = self.apps.lock().expect("apps lock");
        apps.iter().find(|(m, _)| m == mime).map(|(_, a)| a.clone())
    }

    fn file_type(&self, path: &Path) -> Option<String> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(DesktopCall::FileType(path.to_owned()));
        let types = self.file_types.lock().expect("file types lock");
        types
            .iter()
            .find(|(p, _)| Path::new(p) == path)
            .map(|(_, t)| t.clone())
    }

    fn login_shell_editor(&self) -> Option<ShellEditor> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(DesktopCall::LoginEditor);
        self.login_editor.lock().expect("login editor lock").clone()
    }
}

/// A [`FileReader`] answering from a table of paths, counting its `facts` calls; a path not in the
/// table is unreadable (an error). A path the table has facts for has a head: the one
/// [`FakeFiles::set_head`] gave it, else [`FakeFiles::PLAIN`] (mode 0644, plain text).
#[derive(Default)]
pub(super) struct FakeFiles {
    table: Mutex<Vec<(String, Option<FileFacts>)>>,
    heads: Mutex<Vec<(String, FileHead)>>,
    calls: Mutex<usize>,
}

impl FakeFiles {
    /// The head of a file the table has facts for and no head was set for.
    pub(super) const PLAIN: (u32, &'static [u8]) = (0o100_644, b"plain text\n");

    /// A reader answering `entries` (path, facts).
    pub(super) fn with(entries: &[(&str, Option<FileFacts>)]) -> Arc<Self> {
        Arc::new(Self {
            table: Mutex::new(
                entries
                    .iter()
                    .map(|(p, f)| ((*p).to_owned(), f.clone()))
                    .collect(),
            ),
            heads: Mutex::new(Vec::new()),
            calls: Mutex::new(0),
        })
    }

    /// Gives `path` the permission bits `mode` and first bytes `head`.
    pub(super) fn set_head(&self, path: &str, mode: u32, head: &[u8]) {
        let mut heads = self.heads.lock().expect("heads lock");
        heads.retain(|(p, _)| p != path);
        heads.push((
            path.to_owned(),
            FileHead {
                mode,
                head: head.to_vec(),
            },
        ));
    }

    /// Makes `path` answer `facts` from now on (a file written, changed or deleted).
    pub(super) fn set(&self, path: &str, facts: Option<FileFacts>) {
        let mut table = self.table.lock().expect("table lock");
        table.retain(|(p, _)| p != path);
        table.push((path.to_owned(), facts));
    }

    /// How many times `facts` was called.
    pub(super) fn calls(&self) -> usize {
        *self.calls.lock().expect("calls lock")
    }
}

impl FileReader for FakeFiles {
    fn facts(&self, path: &Path) -> Result<Option<FileFacts>, PreviewError> {
        *self.calls.lock().expect("calls lock") += 1;
        let table = self.table.lock().expect("table lock");
        match table.iter().find(|(p, _)| Path::new(p) == path) {
            Some((_, f)) => Ok(f.clone()),
            None => Err(PreviewError::Io {
                path: path.display().to_string(),
                source: io::Error::other("unreadable"),
            }),
        }
    }

    fn head(&self, path: &Path) -> Result<Option<FileHead>, PreviewError> {
        let there = self
            .table
            .lock()
            .expect("table lock")
            .iter()
            .any(|(p, f)| Path::new(p) == path && f.is_some());
        if !there {
            return Ok(None);
        }
        let heads = self.heads.lock().expect("heads lock");
        Ok(Some(
            heads
                .iter()
                .find(|(p, _)| Path::new(p) == path)
                .map_or_else(
                    || FileHead {
                        mode: Self::PLAIN.0,
                        head: Self::PLAIN.1.to_vec(),
                    },
                    |(_, h)| h.clone(),
                ),
        ))
    }
}

/// A client state store that keeps nothing.
struct NoStore;

impl ClientStateStore for NoStore {
    fn load(&self) -> Result<ClientState, StoreError> {
        Ok(ClientState::default())
    }

    fn save(&self, _state: &ClientState) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A client-state store that hands each saved state to a channel.
pub(super) struct SavesTo(pub(super) Mutex<crossbeam_channel::Sender<ClientState>>);

impl ClientStateStore for SavesTo {
    fn load(&self) -> Result<ClientState, StoreError> {
        Ok(ClientState::default())
    }
    fn save(&self, state: &ClientState) -> Result<(), StoreError> {
        let _ = self.0.lock().expect("not poisoned").send(*state);
        Ok(())
    }
}

/// A window `w` × `h` points at the origin.
pub(super) fn window(w: f32, h: f32) -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(w, h))
}

/// `app` with `dialog` open, shown for a few passes in `screen`.
pub(super) fn shown(dialog: Dialog, screen: Rect) -> (ClientApp, FullOutput) {
    let mut app = ClientApp::for_test();
    app.settle();
    assert!(app.open_dialog(dialog));
    let out = app.show_dialog(screen, 8, Vec::new());
    (app, out)
}

/// The dialog's rect: the modal's `Area` rect from egui's memory (the
/// area's size is its contents', the frame; the backdrop is a child `Ui`
/// that does not grow it).
pub(super) fn dialog_rect(app: &ClientApp) -> Rect {
    app.ctx
        .memory(|m| m.area_rect(modal_id()))
        .expect("the dialog is shown")
}

/// Every shape egui drew, nested lists flattened.
pub(super) fn shapes(out: &FullOutput) -> Vec<&Shape> {
    fn walk<'a>(s: &'a Shape, all: &mut Vec<&'a Shape>) {
        if let Shape::Vec(v) = s {
            for s in v {
                walk(s, all);
            }
        } else {
            all.push(s);
        }
    }
    let mut all = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut all);
    }
    all
}

/// The rects of the paint callbacks (the grids the renderer draws) in `out`.
pub(super) fn callback_rects(out: &FullOutput) -> Vec<Rect> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Callback(cb) => Some(cb.rect),
            _ => None,
        })
        .collect()
}

/// The drawn galley of `text` and its rect on screen.
pub(super) fn text(out: &FullOutput, text: &str) -> (std::sync::Arc<Galley>, Rect) {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == text => {
                Some((t.galley.clone(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text:?} is drawn"))
}

/// The button labelled `label`: the smallest drawn rect around its text.
pub(super) fn button(out: &FullOutput, label: &str) -> Rect {
    let (_, inside) = text(out, label);
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.rect.contains_rect(inside) => Some(r.rect),
            _ => None,
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("{label:?} has a button"))
}

/// One pass's input: the window is `screen`, the clock reads `time`.
fn input_at(screen: Rect, time: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(screen),
        time: Some(time),
        events,
        ..RawInput::default()
    }
}

/// The start of every test's egui clock as an [`Instant`].
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The frame's time (`now`) a test frame at `time` on egui's clock gives
/// the window's logic, as eframe's `logic` reads the clock once per frame:
/// timed state (the Overview preview's seen dwell) follows the time the
/// test chose, however long the test takes to run.
fn frame_instant(time: f64) -> Instant {
    *EPOCH + Duration::from_secs_f64(time)
}

/// The `eframe::Frame` the tests' frames run with: no window, no render
/// state. eframe builds it for its own test harness (kittest); here only.
fn test_eframe() -> eframe::Frame {
    eframe::Frame::_new_kittest()
}

/// When a test frame runs.
#[derive(Clone, Copy, Debug)]
enum At {
    /// Seconds after the last pass.
    After(f64),
    /// At this time on egui's clock (it must not go back).
    Time(f64),
}

/// What one test frame gives the window: its events, when it runs, the
/// window's size, whether the window has window focus and whether it
/// is shown. [`FrameIn::new`] (or a `Vec<Event>`) is a shown, focused
/// window of [`AREA`] a second after the last pass, so presses in separate
/// frames are separate clicks.
#[derive(Clone, Debug)]
pub(super) struct FrameIn {
    events: Vec<Event>,
    at: At,
    screen: Rect,
    focused: bool,
    shown: bool,
    closing: bool,
}

impl FrameIn {
    /// `events` in a shown, focused window of [`AREA`], a second after the
    /// last pass.
    pub(super) fn new(events: Vec<Event>) -> Self {
        Self {
            events,
            at: At::After(1.0),
            screen: AREA,
            focused: true,
            shown: true,
            closing: false,
        }
    }

    /// A frame with no events.
    pub(super) fn idle() -> Self {
        Self::new(Vec::new())
    }

    /// Runs `dt` seconds after the last pass (a tenth of a second: a press
    /// and the next frame's release are an egui click).
    pub(super) fn after(mut self, dt: f64) -> Self {
        self.at = At::After(dt);
        self
    }

    /// Runs at `time` on egui's clock (it must not go back).
    pub(super) fn at(mut self, time: f64) -> Self {
        self.at = At::Time(time);
        self
    }

    /// In a window of `screen`.
    pub(super) fn screen(mut self, screen: Rect) -> Self {
        self.screen = screen;
        self
    }

    /// With the window focused (`true`) or not.
    pub(super) fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// The user asked to close the window (its close button): the viewport's `close_requested`.
    pub(super) fn closing(mut self) -> Self {
        self.closing = true;
        self
    }

    /// A hidden window: eframe runs only `logic`, through egui's
    /// `run_logic`, which takes the window's focus from the input and leaves
    /// the rest as the last drawn pass left it. A hidden frame takes no
    /// events (eframe would keep them for the next shown pass).
    pub(super) fn hidden(mut self) -> Self {
        self.shown = false;
        self
    }
}

impl From<Vec<Event>> for FrameIn {
    fn from(events: Vec<Event>) -> Self {
        Self::new(events)
    }
}

/// A context settled over [`AREA`]: a pass registers the background layer
/// there (the panes'). The first pass asks for another; after the second,
/// egui is settled.
fn settled_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    for _ in 0..2 {
        ctx.run_ui(input_at(AREA, 0.0, Vec::new()), |_| {})
            .drop_without_applying_deltas();
    }
    ctx
}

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
        peer.ready(jetty_protocol::PROTO_VERSION);
        let mut app = Self::for_test_offline();
        app.server = Server::Live(conn);
        app
    }

    /// [`Self::for_test`] with no connection: the server connection failed, so nothing
    /// sent reaches anyone and the window is not live.
    // One field per line, as `ClientApp::new` sets them; splitting it would
    // only scatter the fields.
    #[allow(clippy::too_many_lines)]
    pub(super) fn for_test_offline() -> Self {
        let ctx = settled_ctx();
        let settings = Settings::default();
        let bindings = load_bindings(&settings);
        Self {
            chrome: crate::chrome::chrome_colors(&settings.colors),
            connect: Arc::new(|_| Ok(Connection::pair().0)),
            client_env: ClientEnv::default(),
            trace: Arc::new(crate::latency::FrameStamps::new(false)),
            frame_trace: crate::latency::FrameTrace::new(false),
            paint_stamp: Arc::new(jetty_render::PaintStamp::new(None)),
            open_window: Arc::new(|_| Ok(())),
            search: crate::search::SearchSlot::default(),
            mode: crate::key_mode::KeyMode::Normal,
            editor_env: super::EditorVars::default(),
            links: crate::links::LinkState::default(),
            link_worker: super::link_worker::LinkWorker::inline(
                FakeFiles::with(&[]),
                Arc::new(FakeDesktop::default()),
            ),
            link_pill: None,
            link_press: false,
            server: Server::Failed(String::new()),
            new_shortcuts: NewShortcuts::new(&bindings),
            toggle_only: toggle_only(&bindings),
            bindings,
            profiles: ProfileState::load(&settings, None),
            settings_path: std::path::PathBuf::new(),
            ppp: 1.0,
            cell_px: CELL_PX,
            render_changes: RenderChanges::default(),
            transparent: false,
            settings: SettingsState::new(settings, Box::new(TestPort::default())),
            mirror: crate::mirror::Mirror::default(),
            activity_galleys: super::galley_cache::LayoutCache::default(),
            seqs: Vec::new(),
            removed: Vec::new(),
            sent_hz: None,
            inbox: Vec::new(),
            events: Vec::new(),
            key_tags: crate::key_tags::KeyTagger::default(),
            tags: Vec::new(),
            units: Vec::new(),
            window_focus_lost: false,
            other_key_tap: Box::new(jetty_platform::NoKeyTap),
            keys: crate::input_router::KeyRouter::default(),
            ime: crate::ime::ImeUi::default(),
            system_fonts: crate::system_fonts::SystemFonts::none(),
            reported_focus: crate::focus_report::ReportedFocus::default(),
            selection: crate::selection::SelectionState::default(),
            pointer: crate::pointer::PointerState::default(),
            next_request: 0,
            menu: crate::menus::mode::MenuKeys::default(),
            hint_light: crate::menus::hints::HintLight::default(),
            scratch: ScratchUi::default(),
            windows: windows::WindowsUi::default(),
            jetty_mode: ClientState::default().jetty_mode,
            client_state: ClientState::default(),
            client_state_store: Arc::new(NoStore),
            client_state_newer: Arc::default(),
            dialog: super::dialog_slot::DialogSlot::empty(),
            about_icon: super::help::AboutIcon::default(),
            consent_queue: crate::consent::ConsentQueue::default(),
            held_asked: std::collections::HashSet::new(),
            notice: None,
            life: crate::window_life::WindowLife::default(),
            shot: ShotState::new(None),
            device_loss: crate::device_loss::DeviceLoss::new(crate::WindowFailure::default()),
            debug_actions: Vec::new(),
            palette_sources: Vec::new(),
            grid_fit: None,
            workspaces: workspaces::WorkspacesUi::default(),
            toasts: crate::toast::Toasts::default(),
            overview: None,
            overview_list: crate::overview::ListOptions::default(),
            pending_overview: None,
            empty: empty_window::EmptyWindow::new(&AttachTo::Default),
            raise: raise::RaiseUi::default(),
            title: crate::window_title::WindowTitle::default(),
            upgrade: crate::upgrade::UpgradeUi::new(None),
            upgrader: Arc::new(crate::upgrade::NoUpgrade),
            ctx,
        }
    }

    /// Terminals 1 and 2 side by side with 80 × 24 screens (terminals 3 and
    /// 99, which a later view may bring in, have screens too), the keyboard
    /// on terminal 1. One key frame has run, so the terminal area holds
    /// egui's focus and the input method may run.
    pub(super) fn keyboard_on_1() -> Self {
        let mut app = Self::for_test();
        app.show(split(jetty_protocol::SplitDir::Right, term(1), term(2)));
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

    /// A press of `button` at `pos`, in one frame.
    pub(super) fn press_button(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(FrameIn::new(vec![events::button(
            pos,
            button,
            true,
            Modifiers::NONE,
        )]));
    }

    /// A primary press at `pos` with `modifiers` held, in one frame.
    pub(super) fn press_with(&mut self, pos: Pos2, modifiers: Modifiers) {
        self.frame(FrameIn::new(vec![events::button(
            pos,
            PointerButton::Primary,
            true,
            modifiers,
        )]));
    }

    /// A press of `button` at `pos` with `mods` held (from this frame on, as in egui), in one
    /// frame.
    pub(super) fn press_button_with(&mut self, pos: Pos2, button: PointerButton, mods: Modifiers) {
        self.frame(FrameIn::new(vec![
            Event::ModifiersChanged(mods),
            events::button(pos, button, true, mods),
        ]));
    }

    /// A release of `button` at `pos` with `mods` held, in one frame.
    pub(super) fn release_with(&mut self, pos: Pos2, button: PointerButton, mods: Modifiers) {
        self.frame(FrameIn::new(vec![
            Event::ModifiersChanged(mods),
            events::button(pos, button, false, mods),
        ]));
    }

    /// A primary press at `pos`.
    pub(super) fn press_at(&mut self, pos: Pos2) {
        self.press_button(pos, PointerButton::Primary);
    }

    /// A primary release at `pos`.
    pub(super) fn release_at(&mut self, pos: Pos2) {
        self.release_button(pos, PointerButton::Primary);
    }

    /// A release of `button` at `pos`, in one frame.
    pub(super) fn release_button(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(FrameIn::new(vec![events::button(
            pos,
            button,
            false,
            Modifiers::NONE,
        )]));
    }

    /// egui sees the primary release at `pos`, the app does not: a release
    /// the window lost. It is an egui pass, not a frame: the next helper
    /// call is the next frame.
    pub(super) fn lose_release(&mut self, pos: Pos2) {
        let time = self.ctx.input(|i| i.time);
        let release = events::primary(pos, false);
        self.pass_with(time, vec![release], |_, _| {});
    }

    /// The pointer moves to `pos`, in one frame.
    pub(super) fn move_to(&mut self, pos: Pos2) {
        self.frame(FrameIn::new(vec![Event::PointerMoved(pos)]));
    }

    /// Runs one egui pass at `time` seconds with no input events, calling
    /// `draw` with the root `Ui` (the panes' layer). Returns the repaint delay
    /// the pass asked for (`Duration::MAX`: none). egui itself asks for
    /// repaints for two passes after any input; [`Self::for_test`] and
    /// [`Self::hover`] wait those out, so the delay is the app's. `time` must
    /// not go back from one pass to the next (egui asserts it).
    pub(super) fn pass(
        &mut self,
        time: f64,
        mut draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> Duration {
        self.pass_with(time, Vec::new(), |app, ui| draw(app, ui))
    }

    /// Moves the pointer to `pos` (`None`: off the window) at `time`, drawing
    /// nothing, and lets egui settle.
    pub(super) fn hover(&mut self, time: f64, pos: Option<Pos2>) {
        let ev = pos.map_or(Event::PointerGone, Event::PointerMoved);
        self.pass_with(time, vec![ev], |_, _| {});
        self.pass_with(time, Vec::new(), |_, _| {});
    }

    /// The one way a test runs a frame of the window: egui runs a pass of
    /// `input` and, as eframe does, the window's [`logic_frame`] alone for
    /// a hidden window, or [`logic_frame`] then [`ui_frame`] for a shown
    /// one, with a test [`eframe::Frame`] that has no render state (so the
    /// panes' renderer steps are skipped). Returns what egui produced (an
    /// empty output for a hidden window).
    ///
    /// [`logic_frame`]: ClientApp::logic_frame
    /// [`ui_frame`]: ClientApp::ui_frame
    pub(super) fn frame(&mut self, input: impl Into<FrameIn>) -> FullOutput {
        self.frame_then(input, |_| {})
    }

    /// [`Self::frame`], with `after` called at the end of a shown window's
    /// pass, as a popup drawn later in the frame would be.
    pub(super) fn frame_then(
        &mut self,
        input: impl Into<FrameIn>,
        mut after: impl FnMut(&egui::Context),
    ) -> FullOutput {
        let input = input.into();
        debug_assert!(
            input.shown || input.events.is_empty(),
            "a hidden frame takes no events"
        );
        let time = match input.at {
            At::After(dt) => self.ctx.input(|i| i.time) + dt,
            At::Time(t) => t,
        };
        let mut raw = RawInput {
            focused: input.focused,
            ..input_at(input.screen, time, input.events)
        };
        if input.closing {
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .events
                .push(egui::ViewportEvent::Close);
        }
        let ctx = self.ctx.clone();
        let mut frame = test_eframe();
        let now = frame_instant(time);
        if !input.shown {
            let _ = ctx.run_logic(&raw, |ctx| self.logic_frame(ctx, &mut frame, now));
            return FullOutput::default();
        }
        self.run_pass(raw, |app, ui| {
            app.logic_frame(&ui.ctx().clone(), &mut frame, now);
            app.ui_frame(ui, &mut frame);
            after(ui.ctx());
        })
    }

    /// The one egui pass every test frame and pass runs: `draw` with the
    /// root `Ui`; the textures it made are dropped (no renderer takes them).
    fn run_pass(
        &mut self,
        input: RawInput,
        mut draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> FullOutput {
        let ctx = self.ctx.clone();
        let mut out = ctx.run_ui(input, |ui| draw(self, ui));
        out.textures_delta.clear();
        out
    }

    fn pass_with(
        &mut self,
        time: f64,
        events: Vec<Event>,
        draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> Duration {
        self.pass_in(AREA, time, events, draw)
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |v| v.repaint_delay)
    }

    /// Runs one egui pass in a window of `screen` at `time` seconds with
    /// `events`, calling `draw` with the root `Ui`, and returns what egui
    /// produced (its shapes and viewport commands). `time` must not go back.
    pub(super) fn pass_in(
        &mut self,
        screen: Rect,
        time: f64,
        events: Vec<Event>,
        draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> egui::FullOutput {
        self.run_pass(input_at(screen, time, events), draw)
    }

    /// Runs one window frame and drops what it sent: what a window's first
    /// frames send (its window focus, prefs and pace, the keyboard's terminal, the
    /// panes' sizes), so a test sees only what it causes.
    pub(super) fn settle(&mut self) {
        self.frame(FrameIn::idle());
        self.take_sent();
    }

    /// A primary click at `pos` on the open dialog: the pointer moves there
    /// (after the dialog is laid out), then a press and a release a tenth of
    /// a second apart (`show_dialog`'s second between frames is too long for
    /// a click).
    pub(super) fn click_dialog(&mut self, pos: egui::Pos2) {
        self.show_dialog(AREA, 1, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.1));
        }
    }

    /// Shows the open dialog for `frames` window frames ([`Self::frame`]) in
    /// a window of `screen`, each a second after the last, giving `events` to
    /// the last; returns that frame's output. egui needs a few passes to
    /// size a new dialog and centre it.
    pub(super) fn show_dialog(
        &mut self,
        screen: Rect,
        frames: usize,
        mut events: Vec<Event>,
    ) -> egui::FullOutput {
        let mut out = egui::FullOutput::default();
        for n in 1..=frames {
            let time = self.ctx.input(|i| i.time) + 1.0;
            let ev = if n == frames {
                std::mem::take(&mut events)
            } else {
                Vec::new()
            };
            out = self.frame(FrameIn::new(ev).at(time).screen(screen));
        }
        out
    }

    /// Opens About, shows it until it is laid out, and closes it: between
    /// frames, or (`by_button`) by a click on its Close button. The next
    /// frame is the first after the close, where egui still finds the
    /// dialog's layer at `over`: it reads the last pass's layers (#503).
    pub(super) fn close_a_dialog_over(&mut self, over: Pos2, by_button: bool) {
        assert!(self.open_dialog(Dialog::About));
        let out = self.show_dialog(AREA, 3, Vec::new());
        if by_button {
            self.click_dialog(button(&out, "Close").center());
        } else {
            self.close_dialog();
        }
        assert!(!self.dialog.is_open(), "the dialog closed");
        assert_eq!(
            self.ctx.layer_id_at(over).map(|l| l.id),
            Some(modal_id()),
            "egui finds the closed dialog at {over:?}"
        );
        self.take_sent();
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
        peer.ready(jetty_protocol::PROTO_VERSION);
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

    /// Points this window's client-state saves at a channel ([`SavesTo`]):
    /// read them with [`Self::saved_states`].
    pub(super) fn saves_to_channel(&mut self) -> crossbeam_channel::Receiver<ClientState> {
        let (to_store, saved) = crossbeam_channel::unbounded();
        self.client_state_store = Arc::new(SavesTo(Mutex::new(to_store)));
        saved
    }

    /// Every client state this window has saved to `saved` since the last
    /// call. A save is spawned before the call that starts it returns, and
    /// its thread holds a clone of the store until after it has saved; so
    /// once the window holds the only reference again, every save has
    /// reached the channel.
    pub(super) fn saved_states(
        &self,
        saved: &crossbeam_channel::Receiver<ClientState>,
    ) -> Vec<ClientState> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Arc::strong_count(&self.client_state_store) > 1 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            Arc::strong_count(&self.client_state_store),
            1,
            "a save thread is still running"
        );
        saved.try_iter().collect()
    }

    /// Takes `msg` from the server as `logic` does, before this frame's keys,
    /// commands and dialogs: the server's end sends it ([`Peer::deliver`])
    /// and the window's `drain` takes it. Panics with no connection.
    pub(super) fn deliver(&mut self, msg: jetty_protocol::ServerMsg) {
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

    /// One frame at `time` where the modifiers become `mods` (held from then on, as in egui) and
    /// the pointer moves to `pos`. Returns the cursor the frame set (its [`FullOutput`]'s).
    pub(super) fn hover_with(&mut self, time: f64, pos: Pos2, mods: Modifiers) -> egui::CursorIcon {
        let events = vec![Event::ModifiersChanged(mods), Event::PointerMoved(pos)];
        self.frame(FrameIn::new(events).at(time))
            .platform_output
            .cursor_icon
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
        jetty_config::entry(key)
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
    fn the_test_store_meets_the_store_contract() {
        use jetty_core::conformance::{Retention, client_state_store_conformance};
        client_state_store_conformance(|| NoStore, Retention::Discards);
    }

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
