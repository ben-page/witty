//! The Witty window as an eframe app: one window showing one workspace (or,
//! opened with `AttachTo::Overview`, only the Overview until a workspace is
//! chosen there).
//!
//! `accessibility` exposes the focused terminal. `drops` resolves files to
//! a pane. `shell` navigates marked commands and `quick` labels visible matches.
//!
//! # Frame loop
//! `logic` runs before every frame and also while the window is hidden
//! (eframe then skips `ui`): it drains the server's messages (workspace
//! views, screen updates, Recently closed, busy flags) and applies screen
//! updates to its [`TermView`](crate::term_view::TermView)s in place, so the
//! inbox never grows while the window is hidden. `ui` routes keyboard and
//! mouse input, draws the chrome (menu bar, banner, tab bar) and the panes,
//! prepares the visible grids with `witty-render`, and then acknowledges
//! every applied update with `FrameDone`. Acknowledging only after drawing
//! means a hidden window stops acknowledging, so the server's credit window
//! pauses its pushes until the window is drawn again. Pane sizes go out as
//! `Resize` (at most one per terminal per frame); the display's refresh rate
//! goes out as `Pace`.
//!
//! Nothing here waits on the socket: [`Connection`](crate::conn::Connection)
//! queues outgoing messages and its reader thread wakes the UI with a repaint
//! request. Connecting (and restarting the server) runs the injected
//! [`Connect`] on a short-lived background thread; the window never connects
//! itself.
//!
//! This file stays past 400 lines for two reasons: the module list below (the
//! module-docs scan reads it) and the [`ClientApp`] struct (the field ratchet
//! in `layering` reads its fields here).
//!
//! Inline graphics are decoded in the window by `graphics`.
//!
//! Submodules: `options` (what the composition root hands the app:
//! [`AppOptions`], [`first_launch`], [`native_options`]), `new`
//! ([`ClientApp::new`]), `bindings` (the configured key bindings and the
//! profiles' state), `connection` (the connection's lifecycle: connecting,
//! restarting, the connection's end), `pace` (`Pace`, `FrameDone` and the latency
//! trace), `screenshot` (the `--screenshot` debug option), `frame` (the two
//! frame functions eframe calls, `logic_frame` and `ui_frame`), `session`
//! (the server's messages), `git` (interactive repository views), `keys` (keyboard routing, focus movement, tab
//! cycling, scrolling), `shortcuts` (what a shortcut does and doing it),
//! `paste_check` (a paste's route to a terminal), `modes` (entering and
//! ending the keyboard mode), `ime` (input-method composition), `menus` (the
//! menu bar from the keyboard), `command` (menu and palette commands, and the
//! window's facts for them), `close` (closing tabs, panes and an Overview row's
//! terminal, and the question the server's answer asks), `profiles` (starting a launch), `requests`
//! (asking the server for the selected text and the word at a click),
//! `layers` (stack and float controls), `layouts` (workspace templates), `broadcast` (current-tab input review and delivery),
//! `clipboard_request` (consent for writes from terminal programs),
//! `dialog` (the modal dialogs' type), `dialogs` (their dispatcher),
//! `dialog_slot` (the one owner of opening and closing them), `dialog_frame`
//! (the frame they share), `help` (the Help menu's dialogs), `tab_markers`
//! (the Tab markers legend), `consent`, `held_dialog`, `name_dialog`,
//! `paste_dialog` and `reopen` (those dialogs' views and builders),
//! `client_state` (saving the scratch height and the Overview layout),
//! `menu_settings` (zoom, tab style, tab position, saving
//! the font size, through `crate::settings_state`), `settings_dialog` (the
//! settings dialog's state and the one way settings reach the window),
//! `pointer` (mouse and wheel), `drags` (separator and activity panel edge
//! drags), `scrollbar` (the scrollbar in the window), `chrome` (the menu bar,
//! banner and tab bar drawn, the window's title and opacity), `panes` (the
//! panes drawn: geometry, grids, paint, separators), `failed_marks` (the bars
//! beside failed commands), `banner` (the banner's
//! glue: its connection, its "Later", its drawing), `notice` (the notice line and
//! the resize-mode hint), `render_changes` (what the renderer picks up when
//! it is next locked), `ui_font` (live interface font loading),
//! `scratch` (the drop-down scratch terminal), `windows`
//! (opening windows, dragging tabs between them), `workspaces` (the workspace
//! list, workspace commands, renaming, and the preferences the server needs),
//! `workspace_manager` (saved folders, scan roots and live workspaces),
//! `icons` (shared list glyphs),
//! `toasts` (the move offer and where a tab went, drawn at the panes' corner),
//! `activity` (the activity panel beside agent terminals), `messages` (its page of the
//! messages agents exchange, and the window's subscription to them), `overview` (the
//! Overview: a centred sheet over the whole dimmed window, or all of the
//! window but its menu bar when it has no workspace), `empty_window` (a
//! window with no workspace, showing only the Overview), `raise` (raising
//! this window and others with activation tokens, reporting window focus),
//! `toolkit_tokens` (eframe's activation tokens as a window's token source),
//! `focus_report` (what a program is told of focus: the glue of `crate::focus_report`),
//! `search` (the search bar: its keys, the server's answers, the highlights
//! and the overlay), `select_mode` (keyboard select-and-copy: its keys,
//! cursor and hint), `links` (the link under the pointer: its requests,
//! underline and hand pointer), `link_pill` (the pill under an armed link),
//! `image_click` (a click on an image a program drew),
//! `target_menu` (the pane menu's rows for a path or an image),
//! `media` (media cards and their worker), `text_preview` (the document and image side panel),
//! `link_worker` (the thread that checks a link's file, asks the desktop,
//! opens links and the user guides, and runs an upgrade's relaunch),
//! `upgrade` (the glue of an upgrade's two window sides: Upgrade… and the
//! older server's offer, the overlay, the relaunch and the warnings,
//! ADR-0037), `headless` (a window with no render state: the one
//! constructor and frame the tests' app and the benches' window run, and
//! the benches' unlisted hook), and in tests only `test_support` (a
//! `ClientApp` without a window, over an in-memory connection),
//! `session_tests` (the connection's production path), `pointer_tests`,
//! `ime_tests`, `ime_field_tests`, `ime_preview_tests`, `activity_tests`,
//! `links_tests`, `tab_id_tests`, `paste_tests`, `end_workspace_tests`,
//! `key_tag_tests`, `key_text_tests`, `keypad_tests`, `twin_tests` (a main
//! key and its keypad twin held together), `overview_tests`,
//! `overview_look_tests`, `overview_toolbar_tests`, `overview_room_tests`
//! (the Overview's texts stay in their room), `overview_reader_tests` (what a screen reader gets of it), `overview_resize_tests`
//! (typing in the preview resizes its terminal), `preview_typing_tests`,
//! `hints_tests`, `hover_tests` (a tooltip goes when a dialog or a menu opens), `grid_limit_tests` (what size a pane asks for),
//! `resize_tests` (a returning pane), `pane_size_tests` (when a pane takes
//! its terminal's size back from a preview),
//! `cut_search_tests` (what a search cut at its cap says, in the search bar
//! and the Overview), `frame_alloc_tests` (what a frame of the chrome
//! allocates and lays out again), `system_fonts_tests`, `tab_bar_tests`, `switcher_tests` (where the
//! workspace switcher's list opens), and `test_gpu` (a headless render state for the
//! window's frames) with `gpu_tests` (what the frame's end gives back, and
//! where it paints the panes), which need a GPU.

mod accessibility;
mod activity;
#[cfg(test)]
mod activity_tests;
mod banner;
mod bindings;
mod broadcast;
mod chrome;
mod client_state;
mod clipboard_request;
mod close;
mod command;
mod connection;
mod consent;
#[cfg(test)]
mod cut_search_tests;
mod dialog;
mod dialog_frame;
mod dialog_slot;
mod dialogs;
mod drags;
mod drops;
mod empty_window;
#[cfg(test)]
mod end_workspace_tests;
mod failed_marks;
mod focus_report;
mod frame;
#[cfg(test)]
mod frame_alloc_tests;
mod git;
#[cfg(test)]
mod gpu_tests;
mod graphics;
#[cfg(test)]
mod grid_limit_tests;
mod headless;
mod held_dialog;
mod help;
#[cfg(test)]
mod hints_tests;
#[cfg(test)]
mod hover_tests;
mod icons;
mod image_click;
mod ime;
#[cfg(test)]
mod ime_field_tests;
#[cfg(test)]
mod ime_preview_tests;
#[cfg(test)]
mod ime_tests;
#[cfg(test)]
mod key_tag_tests;
#[cfg(test)]
mod key_text_tests;
#[cfg(test)]
mod keypad_tests;
mod keys;
mod layers;
mod layouts;
mod link_pill;
mod link_worker;
mod links;
#[cfg(test)]
mod links_tests;
mod media;
mod menu_settings;
mod menus;
mod messages;
mod modes;
mod name_dialog;
mod new;
mod notice;
mod options;
mod overview;
#[cfg(test)]
mod overview_look_tests;
#[cfg(test)]
mod overview_reader_tests;
#[cfg(test)]
mod overview_resize_tests;
#[cfg(test)]
mod overview_room_tests;
#[cfg(test)]
mod overview_tests;
#[cfg(test)]
mod overview_toolbar_tests;
mod pace;
#[cfg(test)]
mod pane_size_tests;
mod panes;
mod paste_check;
mod paste_dialog;
#[cfg(test)]
mod paste_tests;
mod pointer;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod preview_typing_tests;
mod profiles;
pub(crate) mod quick;
mod raise;
mod render_changes;
mod reopen;
mod requests;
#[cfg(test)]
mod resize_tests;
mod scratch;
mod screenshot;
mod scrollbar;
mod search;
mod select_mode;
mod session;
#[cfg(test)]
mod session_tests;
mod settings_dialog;
mod shell;
mod shortcuts;
#[cfg(test)]
mod switcher_tests;
#[cfg(test)]
mod system_fonts_tests;
#[cfg(test)]
mod tab_bar_tests;
#[cfg(test)]
mod tab_id_tests;
mod tab_markers;
mod target_menu;
#[cfg(test)]
mod test_gpu;
#[cfg(test)]
mod test_support;
mod text_preview;
mod toasts;
mod toolkit_tokens;
#[cfg(test)]
mod twin_tests;
mod ui_font;
mod upgrade;
mod windows;
mod workspace_manager;
mod workspaces;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use egui::Event;
use witty_config::{Action, Chord, Loaded};
use witty_core::{ClientState, ClientStateStore};
use witty_platform::KeyTap;
use witty_protocol::{ClientEnv, ClientMsg, OverviewRequest, ServerMsg, TerminalId};
use witty_render::{PaintStamp, ViewKey};

use crate::conn::{ConnState, Connect};
use crate::device_loss::DeviceLoss;
use crate::focus_report::ReportedFocus;
use crate::input_router::KeyRouter;
use crate::key_mode::KeyMode;
use crate::key_tags::{KeyTag, KeyTagger};
use crate::latency::{FrameStamps, FrameTrace};
use crate::menus::hints::HintLight;
use crate::menus::mode::MenuKeys;
use crate::mirror::Mirror;
use crate::new_button::NewShortcuts;
use crate::palette::PaletteSource;
use crate::pointer::PointerState;
use crate::selection::SelectionState;
use crate::settings_state::{SettingsFileError, SettingsState};
pub use crate::window_target::WindowTarget;
use bindings::{ProfileState, load_bindings, toggle_only};
use connection::Server;
use dialog::{Confirmed, Dialog, PasteFrom};
#[doc(hidden)]
pub use headless::HeadlessPorts;
pub use new::installed_for_launch;
pub use options::{
    AppError, AppOptions, EditorVars, OpenWindow, SaveScreenshot, Screenshot, WindowLaunch,
    first_launch, native_options,
};
use options::{not_launched, see_through};
use render_changes::RenderChanges;
use screenshot::ShotState;

/// The notice for a changed `[window] opacity`: a window opened opaque cannot turn
/// transparent, so a value below 1.0 waits for a new window. A transparent window applies
/// every change live and needs no notice.
fn opacity_notice(opened_transparent: bool, new_opacity: f32) -> Option<&'static str> {
    (!opened_transparent && new_opacity < 1.0)
        .then_some("New windows can use this opacity if the display supports transparency.")
}

/// The window's side of the scratch terminal.
#[derive(Default)]
struct ScratchUi {
    /// Whether the shown scratch terminal has the keyboard (see
    /// [`crate::scratch::key_target`]).
    has_keyboard: bool,
}

/// Progress of the `--grid` option: the window is resized until the first
/// pane holds `target` cells.
struct GridFit {
    target: (u16, u16),
    /// The window size when the last resize was asked for: nothing more is
    /// asked until the window has changed size.
    asked_at: Option<egui::Vec2>,
    attempts: u8,
}

/// The Witty client window.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent window flags, not one state"
)]
pub struct ClientApp {
    ctx: egui::Context,
    /// The menu and tab bars' colours, derived from the colour scheme.
    chrome: crate::chrome::ChromeColors,
    /// Connects the window and its restarts ([`AppOptions::connect`]).
    connect: Connect,
    /// The session variables every attach of this window sends ([`AppOptions::env`]).
    client_env: ClientEnv,
    /// Starts a new window's process ([`AppOptions::open_window`]); called on the link worker, or on exit on the
    /// exiting thread (`on_exit`, after the last frame).
    open_window: OpenWindow,
    /// `$VISUAL` and `$EDITOR`, read once at start; they name the editor a link's file opens in.
    editor_env: EditorVars,
    /// The user's login shell, read once at start ([`AppOptions::login_shell`]); the settings dialog names it.
    login_shell: Option<String>,
    /// The link under the pointer (see `crate::links`).
    links: crate::links::LinkState,
    /// Checks files and asks the desktop for links, and starts new windows' processes, off the UI thread.
    link_worker: link_worker::LinkWorker,
    /// Directory checks and navigation on the folder picker worker.
    files: Arc<dyn witty_preview::FileReader>,
    /// The armed link's pill, as last laid out.
    link_pill: Option<link_pill::PillCache>,
    media: media::Media,
    text_preview: text_preview::Preview,
    /// A Ctrl+click opened a link: its primary release is Witty's too, never reported or ending a
    /// selection.
    link_press: bool,
    /// A press on an image, until it is a click or a drag.
    image_press: Option<image_click::ImagePress>,
    /// What the pane menu's first rows are about, and an image being copied.
    target_menu: target_menu::TargetMenu,
    server: Server,
    /// The latency trace's arrival stamps, shared with every connection's
    /// reader.
    trace: Arc<FrameStamps>,
    /// The latency trace's key-in and paint stamps (see [`crate::latency`]).
    frame_trace: FrameTrace,
    /// Stamped by every terminal paint while the trace is on; read on the
    /// next frame.
    paint_stamp: Arc<PaintStamp>,

    /// The settings in effect: the file's values as last read and this
    /// window's overrides, the port to the file, the settings dialog's
    /// pending Save and the file's errors.
    settings: SettingsState,
    bindings: Vec<(Chord, Action)>,
    /// The `toggle_witty_mode` bindings alone: what a key that would reach a
    /// terminal is matched against while Witty mode is off. Rebuilt with
    /// `bindings`.
    toggle_only: Vec<(Chord, Action)>,
    /// The shortcut text of the New button's window and split rows.
    new_shortcuts: NewShortcuts,
    /// The profiles' shortcuts and tab bar rows, rebuilt with `bindings`.
    profiles: ProfileState,
    /// The config file, which the settings dialog's Open config.toml opens.
    settings_path: PathBuf,
    ppp: f32,
    /// The display's own scale, without the interface's zoom: what the terminal's font is drawn at.
    font_scale: f32,
    /// Cell size in physical pixels, from the renderer.
    cell_px: (f32, f32),
    /// The rows one renderer buffer draws (#403): a pane never asks the server for more, so a
    /// size the renderer cannot draw whole is never asked for.
    grid_limit: witty_render::GridLimit,
    render_changes: RenderChanges,
    /// Whether the window shows the desktop through its default background (opacity below 1.0 at
    /// start, on a display not known to lack compositing); it cannot change afterwards.
    transparent: bool,

    /// The window's copy of the server's model, and the layout.
    mirror: Mirror,
    git: git::GitUi,
    /// The window title, kept to the shown workspace's name.
    title: crate::window_title::WindowTitle,
    /// The title bar winit draws where the compositor draws none.
    title_bar: crate::title_bar::TitleBarUi,
    /// The activity panels' expanded outputs: their layouts and selections,
    /// kept while drawn.
    activity_outputs: activity::OutputCache,
    /// The messages between agents, while a page shows them.
    messages: messages::MessagesUi,
    /// Update sequence numbers applied this frame, acknowledged after drawing.
    seqs: Vec<u64>,
    /// Views (terminals, the Overview's preview) whose GPU state should be dropped.
    removed: Vec<ViewKey>,
    sent_hz: Option<f32>,

    inbox: Vec<ServerMsg>,
    events: Vec<Event>,
    /// Matches the key tap's records to the frame's key events (ADR-0033).
    key_tags: KeyTagger,
    /// The tag of each of `events`, by index, filled before any mode sees them.
    tags: Vec<Option<KeyTag>>,
    /// `events` paired into units (a press with its text), with their tags: what the mode chain takes. Reused
    /// across frames.
    units: Vec<crate::key_units::UnitAt>,
    /// The window lacked the keyboard in this pass, or in one since the tagger last drained the tap while the
    /// window had it: what the tagger drains next may be from before the window focus change.
    window_focus_lost: bool,
    /// The key tap while the window has no session: `NoKeyTap`, or a test's.
    other_key_tap: Box<dyn KeyTap>,
    keys: KeyRouter,
    /// Escape dismissed a popup or was taken by a mode. Its repeats
    /// belong to that same press until it comes up.
    dismissed_escape: bool,
    /// Input-method composition: the preedit and the terminal it belongs to.
    ime: crate::ime::ImeUi,
    /// Live interface font selection, independent of the terminal atlas.
    ui_font: ui_font::UiFont,
    /// The system's fonts for what the chrome's fonts lack, until egui has them.
    system_fonts: crate::system_fonts::SystemFonts,
    /// What the focus reports last sent to the server said.
    reported_focus: ReportedFocus,
    reading: accessibility::Reading,
    /// The selection, the word span asked for, who asked for each copy, and
    /// the paste waiting for the clipboard.
    selection: SelectionState,
    shell: shell::Navigation,
    /// The drags, the presses reported to programs, the click count and the
    /// wheel's remainder.
    pointer: PointerState,
    /// The id the next `Span` or `LinkAt` request carries ([`Self::next_request_id`]).
    next_request: u32,
    /// The keyboard mode, one at a time: menu mode, resize mode, the search
    /// bar or select mode. Which mode is on changes only through
    /// `enter_mode` and `end_mode` (`app/modes.rs`).
    mode: KeyMode,
    /// What menu mode keeps while off: an Alt press in progress, and the
    /// repeats of the key that ended it, which it drops.
    menu: MenuKeys,
    /// Lights the bar's letters while a chord modifier is held alone; fed every drawn frame's
    /// events (`app/chrome.rs`).
    hint_light: HintLight,
    /// The search request ids, which outlive each search bar.
    search: crate::search::SearchSlot,
    scratch: ScratchUi,
    windows: windows::WindowsUi,
    client_state: ClientState,
    /// Witty mode (the menu chords) is on, app-wide: the server's value once it sent one, else the saved one.
    witty_mode: bool,
    client_state_store: Arc<dyn ClientStateStore>,
    catalog: witty_core::CatalogPort,
    /// Whether a refusal to save over a newer client-state file has been warned about.
    client_state_newer: Arc<witty_core::NewerOnce>,

    /// The reviewed panes, only during an active broadcast.
    broadcast: Option<broadcast::Review>,
    /// The open dialog: opened and closed only through `dialog_slot`.
    dialog: dialog_slot::DialogSlot,
    /// About's icon, loaded the first time About opens.
    about_icon: help::AboutIcon,
    /// Consent requests that arrived while a dialog was open.
    consent_queue: crate::consent::ConsentQueue,
    /// Restored terminals whose held command this window already asked about: Cancel leaves the command held
    /// without asking again here.
    held_asked: std::collections::HashSet<TerminalId>,
    /// The notice on the notice line, and when it expires (see `notice`).
    notice: Option<(String, Instant)>,
    /// `notice` is what the window opened with: the server's first goes under it.
    notice_is_opening: bool,
    /// Quit sent, nothing to detach from, "Later" chosen on the banner.
    life: crate::window_life::WindowLife,

    shot: ShotState,
    /// A lost GPU device, handed over by wgpu's callback; it closes the window.
    device_loss: DeviceLoss,
    debug_actions: Vec<Action>,
    palette_sources: Vec<Box<dyn PaletteSource>>,
    graphics: graphics::Graphics,
    grid_fit: Option<GridFit>,
    /// Whether the window was in use (focused, its Overview closed) when last
    /// noted: the edge into use lets a stuck take-back go out again
    /// ([`ClientApp::note_in_use`]).
    was_in_use: bool,
    workspaces: workspaces::WorkspacesUi,
    /// The closes the server may still answer with a question.
    closes: close::Closes,
    /// The offer to move a terminal to its repo's workspace, and where a tab went.
    toasts: crate::toast::Toasts,
    /// The Overview overlay, while open.
    overview: Option<crate::overview::overlay::OverviewState>,
    /// The Overview's grouping, filter and search while it is closed: they
    /// last for the window's life (never saved), Status by default.
    overview_list: crate::overview::ListOptions,
    /// The Overview request to open once connected (`AppOptions::overview`).
    pending_overview: Option<OverviewRequest>,
    /// A connection cut before its `Welcome` was tried again: a second such cut shows the banner. Cleared by the next
    /// end after a `Welcome`, a restart or Restart Now…, not by the `Welcome` itself.
    cut_retried: bool,
    /// A refusal already announced for the pending attach. Outlives the notice until `Welcome`.
    pending_refusal: Option<Arc<bindings::LaunchRefusal>>,
    /// What this window was launched to attach, kept for the one reconnect after an upgrade or a restart it ran
    /// (`None` once used, once a connection is welcomed, since the window then attached as launched, and for a window
    /// with nothing to re-run).
    launch_request: Option<connection::LaunchRequest>,
    /// The request a connect is running, until the connect succeeds.
    request_in_flight: Option<connection::LaunchRequest>,
    /// The request a failed connect gave back: the next try runs it.
    retry_request: Option<connection::LaunchRequest>,
    /// Whether this window still has no workspace.
    empty: empty_window::EmptyWindow,
    /// Raising this window and others, and reporting its focus.
    raise: raise::RaiseUi,
    /// Both sides of an upgrade, and the text this window carries across a relaunch.
    upgrade: crate::upgrade::UpgradeUi,
    /// The keeper, the starter and the `exec` ([`AppOptions::upgrade`]).
    upgrader: Arc<dyn crate::upgrade::UpgradePort>,
}

impl ClientApp {
    /// Takes in the settings file's errors at start
    /// (`AppOptions::settings_errors`): the window opens with a notice, and
    /// the settings dialog lists them until a reload has none, as after a
    /// reload with errors.
    fn take_startup_errors(&mut self, errors: Vec<SettingsFileError>) {
        self.show_startup_notice(&errors);
        self.settings.set_errors(errors);
    }

    /// The connection state as this window has taken it ([`Server::state`]);
    /// `None` while connecting or after a failure.
    fn conn_state(&self) -> Option<ConnState> {
        self.server.state()
    }

    /// Whether the server connection is live (the handshake may still be in progress).
    fn is_live(&self) -> bool {
        self.conn_state().is_some()
    }

    /// Queues a message for the server (dropped when not connected). While the server hands its terminals to a
    /// newer build, only `Detach` goes (ADR-0037): nothing half-typed or half-dragged reaches a shell.
    /// After an aborted upgrade, nothing that would leave this window's terminals in a workspace no window shows
    /// goes either (the next frame says so).
    fn send(&self, msg: ClientMsg) {
        self.try_send(msg);
    }

    /// The renderer supplies whole physical pixels. Never substitute a guessed size.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "whole u16 pixels checked below"
    )]
    fn cell_pixels(&self) -> Option<(u16, u16)> {
        let (w, h) = self.cell_px;
        let valid = |px: f32| (1.0..=f32::from(u16::MAX)).contains(&px) && px.fract() == 0.0;
        (valid(w) && valid(h)).then_some((w as u16, h as u16))
    }

    /// [`Self::send`], returning whether `msg` was queued for the server.
    fn try_send(&self, mut msg: ClientMsg) -> bool {
        if self.upgrade.holds_input() && !matches!(msg, ClientMsg::Detach) {
            return false;
        }
        let shows_workspace = self.mirror.workspace().is_some();
        if self
            .upgrade
            .refuses(&msg, shows_workspace, |target| self.switches_to(target))
        {
            // `say_refused` runs in `logic`, which may be past for this frame.
            self.ctx.request_repaint();
            return false;
        }
        // Panes and Overview previews use this window's renderer, including a preview giving back its grid.
        if let ClientMsg::Resize { cell_px, .. } = &mut msg {
            *cell_px = self.cell_pixels();
        }
        match &self.server {
            Server::Live(c) => c.send(msg),
            Server::Connecting(_) | Server::Ended(..) | Server::Failed(_) => false,
        }
    }

    /// The part of `logic` that needs no `eframe::Frame` and reads the
    /// window focus or the settings, in its order: the Overview's rows, the
    /// seen marks, the window focus report, the menus a focus loss closes
    /// ([`Self::close_menus_on_focus_loss`]), the keypad record a focus loss
    /// drops ([`Self::lose_window_focus`]), then the settings and the focus
    /// reports ([`Self::sync_settings_and_focus`]). In `logic` because eframe
    /// calls only `logic` for a hidden window; the steps `logic` runs after it
    /// (tokens, launches, a dropped tab, the title) read neither. The tests'
    /// harness's hidden and shown window passes run it through `logic_frame`.
    fn frame_free_logic(&mut self, ctx: &egui::Context, now: Instant) {
        self.check_broadcast();
        self.refresh_overview();
        self.send_seen(ctx, now);
        self.report_window_focus(ctx);
        self.close_menus_on_focus_loss(ctx);
        // A keypad record must not outlive window focus: no
        // press can claim it, and it must not tag one after window focus returns
        // (`tag_keys` also drops what it drains next).
        if !window_has_focus(ctx) {
            // A hidden window can receive output without a UI pass. Don't
            // announce that backlog when the window becomes visible again.
            self.reset_announcements();
            self.lose_window_focus();
        }
        self.sync_settings_and_focus();
    }

    /// Replaces the key tap used while the window has no session.
    #[cfg(test)]
    fn set_key_tap(&mut self, tap: Box<dyn KeyTap>) {
        self.other_key_tap = tap;
    }

    /// Applies the config file's reloads, sends changed prefs and sends
    /// focus reports. From [`Self::frame_free_logic`].
    fn sync_settings_and_focus(&mut self) {
        self.reload_settings();
        self.sync_prefs();
        self.send_focus_reports();
    }

    /// Shows the menu choices' write errors, then applies the config file's
    /// reads in the order they were made (`apply_file_reads`): the last one
    /// applied is the newest file.
    fn reload_settings(&mut self) {
        for e in self.settings.take_write_errors() {
            self.show_notice(format!("Settings not saved: {e}"));
        }
        self.apply_file_reads();
    }

    /// One read of the config file, by the watcher or after a Save. Every
    /// read applies ([`Self::on_settings_loaded`]): a key that failed holds
    /// the value in use. Its errors are shown and kept for the settings
    /// dialog's banner; applying clears the banner, so they are set after it.
    fn apply_reload(&mut self, loaded: Loaded) {
        let errors: Vec<SettingsFileError> =
            loaded.errors.iter().map(SettingsFileError::from).collect();
        self.on_settings_loaded(loaded.settings, &errors);
        if !errors.is_empty() {
            self.show_notice(notice::settings_errors(&errors));
            self.settings.set_errors(errors);
        }
    }

    /// Runs the debug actions once the focused terminal has a screen.
    fn run_debug_actions(&mut self) {
        if self.debug_actions.is_empty() {
            return;
        }
        let ready = self
            .mirror
            .focused()
            .and_then(|t| self.mirror.term(t))
            .is_some_and(|v| v.grid.rows() > 0);
        if ready {
            for a in std::mem::take(&mut self.debug_actions) {
                self.run_action(a);
            }
        }
    }
}

impl eframe::App for ClientApp {
    /// Nothing behind the panels when the window is transparent, so the desktop shows through
    /// wherever nothing paints.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.transparent {
            [0.0; 4]
        } else {
            // eframe's own default, kept for opaque windows.
            egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }

    /// With the latency trace on, stamps the frame's key arrival; it is
    /// logged at the frame's end, so no log write delays the key (see
    /// [`crate::latency`]).
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if self.frame_trace.on() {
            self.frame_trace
                .key_in(&raw_input.events, witty_platform::monotonic_ns);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // The frame's time: read here once, so the logic takes it as an
        // argument and a test's frames choose it.
        self.logic_frame(ctx, frame, Instant::now());
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.ui_frame(ui, frame, Instant::now());
    }

    fn on_exit(&mut self) {
        self.exit_within(connection::WRITE_EXIT_WAIT, windows::LAUNCH_EXIT_WAIT);
    }
}

impl ClientApp {
    /// `on_exit`, waiting at most `write_wait` for the connection's writer to write what the window queued last
    /// (its `Detach`), then at most `launch_wait` for the launches the link worker holds. The server hears first that
    /// the window goes, so the launches' wait delays no `Detach`; then the windows this one asked for open, oldest
    /// first.
    fn exit_within(&mut self, write_wait: std::time::Duration, launch_wait: std::time::Duration) {
        // Closing the window leaves the open dialog unanswered: a consent
        // dialog answers Not now.
        self.close_dialog();
        self.finish_preview_on_exit();
        if self.life.detach() {
            self.send(ClientMsg::Detach);
        }
        // The process's exit would end the writer before it wrote them (#127).
        if let Some(conn) = self.server.conn()
            && !conn.flush(write_wait)
        {
            tracing::debug!(
                ?write_wait,
                "the writer did not confirm the last messages before the exit"
            );
        }
        self.flush_launches(launch_wait);
    }
}

/// Whether the window has window focus, read so
/// that it is current in `logic` too: egui's `run_logic`, which eframe runs
/// for a pass of `logic` alone (a hidden window), updates `raw.focused` and
/// leaves `focused` as the last drawn pass set it. In a drawn pass the two
/// are equal.
fn window_has_focus(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.raw.focused)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPACITY_NOTICE: &str =
        "New windows can use this opacity if the display supports transparency.";

    #[test]
    fn opacity_change_needs_a_new_window_notice() {
        let notice = opacity_notice(false, 0.8);
        assert_eq!(notice, Some(OPACITY_NOTICE));
        // Back to opaque in an opaque window: nothing to wait for.
        assert_eq!(opacity_notice(false, 1.0), None);
        // A transparent window applies every change live.
        assert_eq!(opacity_notice(true, 0.8), None);
        assert_eq!(opacity_notice(true, 1.0), None);
    }

    #[test]
    fn opacity_on_reload_depends_on_how_the_window_opened() {
        use witty_platform::Compositing;

        for (start, display, live) in [
            (1.0, Compositing::Composited, false),
            (0.85, Compositing::NotComposited, false),
            (0.85, Compositing::Composited, true),
            (0.85, Compositing::Unknown, true),
        ] {
            let mut app = ClientApp::for_test();
            app.settings.get_mut().window.opacity = start;
            app.transparent = see_through(start, display);
            let initial = if live { start } else { 1.0 };
            assert_eq!(app.window_opacity().to_bits(), initial.to_bits());

            for opacity in [0.7, 1.0, 0.6] {
                let mut new = app.settings.get().clone();
                new.window.opacity = opacity;
                app.on_settings_loaded(new, &[]);
                let drawn = if live { opacity } else { 1.0 };
                assert_eq!(app.window_opacity().to_bits(), drawn.to_bits());
                assert_eq!(
                    app.notice.take().as_ref().map(|(text, _)| text.as_str()),
                    (!live && opacity < 1.0).then_some(OPACITY_NOTICE),
                    "opened at {start} on {display:?}, changed to {opacity}"
                );
            }
        }
    }

    /// Settings whose default profile starts in `~/x`, and a home that takes the expanded folder over the wire's
    /// cap: the default launch is refused.
    pub(super) fn refused_default(app: &mut ClientApp) {
        let i = app.settings.get().default_profile_index();
        app.settings.get_mut().profiles[i].cwd = witty_config::ProfileCwd::Fixed("~/x".into());
        app.profiles.home = Some(format!("/{}", "h".repeat(witty_protocol::MAX_ARG)));
    }

    #[test]
    fn a_refused_first_launch_is_said_once_the_window_is_up() {
        let mut app = ClientApp::for_test();
        refused_default(&mut app);
        let refused = app.profiles.first_launch(app.settings.get(), None);
        let e = refused.clone().expect_err("refused");
        app.note_refused_launch(refused.err().as_ref());
        assert_eq!(
            app.notice.as_ref().map(|(t, _)| t.as_str()),
            Some(not_launched(&e).as_str())
        );
        assert!(not_launched(&e).starts_with("Not launched: path is "));
        // After a notice the window opened with (settings errors), both are said.
        let mut app = ClientApp::for_test();
        app.take_startup_errors(vec!["bad key".into()]);
        let before = app.notice.clone().expect("the settings notice").0;
        app.note_refused_launch(Some(&e));
        assert_eq!(
            app.notice.map(|(t, _)| t),
            Some(format!("{before}\n{}", not_launched(&e)))
        );
    }
}
