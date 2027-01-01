//! A window with no render state: the one constructor the tests' app
//! (`test_support`) and the benches' window ([`ClientApp::headless`]) are
//! built with, and the one frame they run ([`ClientApp::headless_frame`]):
//! egui runs a pass and the window's own `logic_frame` (at the frame's time,
//! which comes in as an argument) then `ui_frame` run in it, as eframe runs
//! them, with eframe's test frame (no window, no render state, so the
//! panes' renderer steps are skipped).
//!
//! The `#[doc(hidden)]` items exist for `benches/frame.rs`, which links the
//! library without `cfg(test)` (as `witty_render::RenderShared::with_font_db`
//! exists for that crate's tests): they are not API. A bench builds the
//! window from fakes of the public ports, talks to it as the server through
//! a [`Peer`], and sets what no message reaches: a command, as a menu runs
//! it, and the settings dialog's font list, which a window reads from its
//! renderer; and it waits for the system's fonts in its setup.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{FullOutput, RawInput};
use witty_config::Settings;
use witty_core::{ClientState, ClientStateStore};
use witty_platform::{Desktop, MountTable};
use witty_preview::FileReader;
use witty_protocol::AttachTo;
use witty_render::FontFamilies;

use super::link_worker::LinkWorker;
use super::{
    ClientApp, ProfileState, RenderChanges, ScratchUi, Server, ShotState, empty_window,
    load_bindings, raise, toggle_only, windows, workspaces,
};
use crate::chrome;
use crate::command::Command;
use crate::conn::{Connect, Connection, Peer};
use crate::new_button::NewShortcuts;
use crate::settings_port::SettingsPort;
use crate::settings_state::SettingsState;

/// What a window with no render state is built from: the parts that differ
/// between the tests' app and a bench's window (the egui context, the
/// settings and their port, the connection, the link worker, the client
/// state's store, the system fonts and the cell size).
/// `ClientApp::from_parts` says how it sets every other field.
pub(super) struct Parts {
    /// The egui context the window runs in.
    pub(super) ctx: egui::Context,
    /// The settings in effect at start.
    pub(super) settings: Settings,
    /// The window's way to the settings file.
    pub(super) settings_port: Box<dyn SettingsPort>,
    /// The server connection, as the window starts with it.
    pub(super) server: Server,
    /// What a restart connects with.
    pub(super) connect: Connect,
    /// Checks files and asks the desktop for links.
    pub(super) link_worker: LinkWorker,
    pub(super) desktop: Arc<dyn Desktop>,
    pub(super) files: Arc<dyn FileReader>,
    /// Saves the client state.
    pub(super) client_state_store: Arc<dyn ClientStateStore>,
    /// The system's fonts for what the chrome's fonts lack, on their way to
    /// egui.
    pub(super) system_fonts: crate::system_fonts::SystemFonts,
    /// The cell size in physical pixels, at one pixel per point.
    pub(super) cell_px: (f32, f32),
}

/// The ports a bench's headless window is built from ([`ClientApp::headless`]):
/// fakes of the public port traits. For the benches: not API.
#[doc(hidden)]
pub struct HeadlessPorts {
    /// The settings in effect at start.
    pub settings: Settings,
    /// The window's way to the settings file.
    pub settings_port: Box<dyn SettingsPort>,
    /// Checks and sniffs a link's file (on the link worker's thread).
    pub files: Arc<dyn FileReader>,
    /// The mounts, for a file check that hangs.
    pub mounts: Arc<dyn MountTable>,
    /// Opens addresses and files (on the link worker's thread).
    pub desktop: Arc<dyn Desktop>,
    /// Saves the client state.
    pub client_state_store: Arc<dyn ClientStateStore>,
    /// The cell size in physical pixels, at one pixel per point (a window
    /// asks its renderer).
    pub cell_px: (f32, f32),
}

impl ClientApp {
    /// The window built from `p`, with no render state. The fields `p`
    /// names come from `p`; the chrome's colors, the bindings and the
    /// profiles come from its settings, as `ClientApp::new` derives them.
    /// Every other field is as `ClientApp::new` sets it for options with no
    /// launch extras: no client or editor environment, home, settings path,
    /// saved client state, open-window hook, latency trace, screenshot, debug
    /// actions, palette sources, grid target, Overview to open or attach
    /// target, a default window failure with no device to lose, and an
    /// opaque window (`window.opacity` is not read) at one pixel per point.
    /// Unlike `ClientApp::new`, it gives the settings port no wake (no
    /// `set_wake`: a read the port finishes repaints nothing), starts no
    /// connect and takes no startup settings errors or refused first launch.
    // One field per line, as `ClientApp::new` sets them; splitting it would
    // only scatter the fields.
    #[allow(clippy::too_many_lines)]
    pub(super) fn from_parts(p: Parts) -> Self {
        let settings = p.settings;
        let bindings = load_bindings(&settings);
        Self {
            chrome: chrome::chrome_colors(&settings.colors),
            connect: p.connect,
            client_env: witty_protocol::ClientEnv::default(),
            trace: Arc::new(crate::latency::FrameStamps::new(false)),
            frame_trace: crate::latency::FrameTrace::new(false),
            paint_stamp: Arc::new(witty_render::PaintStamp::new(None)),
            open_window: Arc::new(|_| Ok(())),
            search: crate::search::SearchSlot::default(),
            mode: crate::key_mode::KeyMode::Normal,
            editor_env: super::EditorVars::default(),
            login_shell: None,
            links: crate::links::LinkState::default(),
            files: p.files,
            link_worker: p.link_worker,
            link_pill: None,
            media: super::media::Media::default(),
            text_preview: super::text_preview::Preview::new(p.desktop),
            link_press: false,
            image_press: None,
            target_menu: super::target_menu::TargetMenu::default(),
            server: p.server,
            new_shortcuts: NewShortcuts::new(&bindings),
            toggle_only: toggle_only(&bindings),
            bindings,
            profiles: ProfileState::load(&settings, None),
            settings_path: std::path::PathBuf::new(),
            ppp: 1.0,
            font_scale: 1.0,
            cell_px: p.cell_px,
            grid_limit: witty_render::GridLimit::NONE,
            render_changes: RenderChanges::default(),
            transparent: false,
            settings: SettingsState::new(settings, p.settings_port),
            git: super::git::GitUi::default(),
            mirror: crate::mirror::Mirror::default(),
            activity_outputs: super::activity::OutputCache::default(),
            messages: super::messages::MessagesUi::default(),
            seqs: Vec::new(),
            removed: Vec::new(),
            sent_hz: None,
            inbox: Vec::new(),
            events: Vec::new(),
            key_tags: crate::key_tags::KeyTagger::default(),
            tags: Vec::new(),
            units: Vec::new(),
            window_focus_lost: false,
            other_key_tap: Box::new(witty_platform::NoKeyTap),
            keys: crate::input_router::KeyRouter::default(),
            dismissed_escape: false,
            ime: crate::ime::ImeUi::default(),
            ui_font: super::ui_font::UiFont::default(),
            system_fonts: p.system_fonts,
            broadcast: None,
            reported_focus: crate::focus_report::ReportedFocus::default(),
            reading: super::accessibility::Reading::default(),
            selection: crate::selection::SelectionState::default(),
            shell: super::shell::Navigation::default(),
            pointer: crate::pointer::PointerState::default(),
            next_request: 0,
            menu: crate::menus::mode::MenuKeys::default(),
            hint_light: crate::menus::hints::HintLight::default(),
            scratch: ScratchUi::default(),
            windows: windows::WindowsUi::default(),
            witty_mode: ClientState::default().witty_mode,
            client_state: ClientState::default(),
            client_state_store: p.client_state_store,
            catalog: Arc::new(|_| Ok(witty_core::WorkspaceCatalog::default())),
            client_state_newer: Arc::default(),
            dialog: super::dialog_slot::DialogSlot::empty(),
            about_icon: super::help::AboutIcon::default(),
            consent_queue: crate::consent::ConsentQueue::default(),
            held_asked: std::collections::HashSet::new(),
            notice: None,
            notice_is_opening: false,
            life: crate::window_life::WindowLife::default(),
            shot: ShotState::new(None),
            device_loss: crate::device_loss::DeviceLoss::new(crate::WindowFailure::default()),
            debug_actions: Vec::new(),
            palette_sources: Vec::new(),
            graphics: super::graphics::Graphics::default(),
            grid_fit: None,
            was_in_use: false,
            workspaces: workspaces::WorkspacesUi::default(),
            closes: super::close::Closes::default(),
            toasts: crate::toast::Toasts::default(),
            overview: None,
            overview_list: crate::overview::ListOptions::default(),
            pending_overview: None,
            cut_retried: false,
            pending_refusal: None,
            launch_request: None,
            request_in_flight: None,
            retry_request: None,
            empty: empty_window::EmptyWindow::new(&AttachTo::Default),
            raise: raise::RaiseUi::default(),
            title: crate::window_title::WindowTitle::default(),
            title_bar: crate::title_bar::TitleBarUi::default(),
            upgrade: crate::upgrade::UpgradeUi::new(None),
            upgrader: Arc::new(crate::upgrade::NoUpgrade),
            ctx: p.ctx,
        }
    }

    /// A window in `ctx` with no render state, live and welcomed over an
    /// in-memory connection whose server end is the returned [`Peer`]; with
    /// the chrome's fonts and style installed in `ctx` and the system's fonts
    /// started, as `ClientApp::new` installs and starts them, and its link
    /// worker on its own thread. For the benches:
    /// not API.
    #[doc(hidden)]
    pub fn headless(ctx: egui::Context, ports: HeadlessPorts) -> (Self, Peer) {
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        chrome::install_fonts(&ctx);
        chrome::apply_style(&ctx, &chrome::chrome_colors(&ports.settings.colors));
        let (conn, peer) = Connection::pair();
        peer.ready(witty_protocol::PROTO_VERSION);
        let wake = ctx.clone();
        let link_worker = LinkWorker::spawn(
            ports.files.clone(),
            ports.desktop.clone(),
            ports.mounts,
            false,
            move || {
                wake.request_repaint();
            },
        );
        let app = Self::from_parts(Parts {
            ctx,
            settings: ports.settings,
            settings_port: ports.settings_port,
            server: Server::Live(conn),
            // A restart connects to no one: nothing serves the new pair.
            connect: Arc::new(|_| Ok(Connection::pair().0)),
            link_worker,
            files: ports.files,
            desktop: ports.desktop,
            client_state_store: ports.client_state_store,
            // As `ClientApp::new` starts them: the frame gives them to egui
            // once their scan is done.
            system_fonts: crate::system_fonts::SystemFonts::start(),
            cell_px: ports.cell_px,
        });
        (app, peer)
    }

    /// One shown frame of `input` at `now` (the frame's time), the window's
    /// [`Self::run_frame`]. For the benches: not API.
    #[doc(hidden)]
    pub fn headless_frame(&mut self, input: RawInput, now: Instant) -> FullOutput {
        self.run_frame(input, now, |_| {})
    }

    /// Carries out `cmd` as a menu or a shortcut does. For the benches: not
    /// API.
    #[doc(hidden)]
    pub fn headless_run(&mut self, cmd: Command) {
        self.run(cmd);
    }

    /// Gives the open settings dialog `fonts` as its font list, as a window
    /// does from its renderer once the dialog opens; false with no settings
    /// dialog open. For the benches: not API.
    #[doc(hidden)]
    pub fn headless_font_families(&mut self, fonts: FontFamilies) -> bool {
        self.give_font_families(fonts)
    }

    /// Waits up to `limit` for the system's fonts (started by
    /// [`Self::headless`], as a window starts them) and gives them to egui,
    /// as the window's frame does once they are ready: the frames after it
    /// run in the state a window settles into. Once it returns, nothing is
    /// pending: no later frame gives egui system fonts. For the benches: not
    /// API.
    ///
    /// # Panics
    /// If the system font scan has not finished within `limit`.
    #[doc(hidden)]
    pub fn headless_wait_for_system_fonts(&mut self, limit: Duration) {
        assert!(
            self.system_fonts.settle_within(&self.ctx, limit),
            "the system font scan did not finish within {limit:?}"
        );
    }

    /// One shown frame: egui runs a pass of `input` and, as eframe does,
    /// the window's `logic_frame` (at `now`, the frame's time, which the
    /// caller chooses as eframe's `logic` reads it once) then `ui_frame` run
    /// in it with eframe's test frame, which has no render state (the panes'
    /// renderer steps are skipped); `after` is called at the end of the pass,
    /// as a popup drawn later in the frame would be. Returns what egui
    /// produced.
    pub(super) fn run_frame(
        &mut self,
        input: RawInput,
        now: Instant,
        after: impl FnMut(&egui::Context),
    ) -> FullOutput {
        self.run_frame_in(input, now, &mut eframe::Frame::_new_kittest(), after)
    }

    /// [`Self::run_frame`] in `frame`: the window's frame functions get
    /// `frame`, so its render state (if any) is the one the panes' renderer
    /// steps use.
    pub(super) fn run_frame_in(
        &mut self,
        input: RawInput,
        now: Instant,
        frame: &mut eframe::Frame,
        mut after: impl FnMut(&egui::Context),
    ) -> FullOutput {
        self.run_pass(input, |app, ui| {
            app.logic_frame(&ui.ctx().clone(), frame, now);
            app.ui_frame(ui, frame, now);
            after(ui.ctx());
        })
    }

    /// One egui pass of `input`: `draw` with the root `Ui`; the textures it
    /// made are dropped (no renderer takes them).
    pub(super) fn run_pass(
        &mut self,
        input: RawInput,
        mut draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> FullOutput {
        let ctx = self.ctx.clone();
        let mut out = ctx.run_ui(input, |ui| draw(self, ui));
        out.textures_delta.clear();
        out
    }
}

#[cfg(test)]
mod tests {
    use egui::RawInput;
    use witty_protocol::{ClientMsg, Pos, ScreenView, ServerMsg};

    use super::*;
    use crate::app::test_support::{AREA, FakeDesktop, FakeFiles, NoStore, frame_instant, tabs};
    use crate::mirror::test_views::update;
    use crate::settings_port::fake::TestPort;

    /// A bench's window: [`ClientApp::headless`] over the tests' fakes.
    fn headless() -> (ClientApp, Peer) {
        ClientApp::headless(
            egui::Context::default(),
            HeadlessPorts {
                settings: Settings::default(),
                settings_port: Box::new(TestPort::default()),
                files: FakeFiles::with(&[]),
                desktop: Arc::new(FakeDesktop::default()),
                mounts: Arc::new(witty_platform::NoMountTable),
                client_state_store: Arc::new(NoStore),
                cell_px: (8.0, 16.0),
            },
        )
    }

    /// One frame of no events in [`AREA`] at `time` seconds.
    fn idle(time: f64) -> RawInput {
        RawInput {
            screen_rect: Some(AREA),
            time: Some(time),
            ..RawInput::default()
        }
    }

    #[test]
    fn a_headless_window_is_welcomed_draws_the_chrome_and_acknowledges_what_it_applied() {
        let (mut app, peer) = headless();
        peer.deliver(ServerMsg::Workspace(tabs(&[(1, 1)], 0)));
        // A valid update: the server checks give every row its start.
        let mut u = update(1, 7);
        u.row_starts = Some(
            (0..u64::from(u.rows))
                .map(|line| Pos::new(ScreenView::Primary, line, 0))
                .collect(),
        );
        peer.deliver(ServerMsg::TermUpdate(u));
        let out = app.headless_frame(idle(1.0), frame_instant(1.0));
        assert!(!out.shapes.is_empty(), "the frame drew nothing");
        let sent = peer.sent();
        // `Pace` goes out only once the connection is ready.
        assert!(
            sent.iter().any(|m| matches!(m, ClientMsg::Pace { .. })),
            "{sent:?}"
        );
        assert!(
            sent.iter()
                .any(|m| matches!(m, ClientMsg::FrameDone { seq: 7, .. })),
            "{sent:?}"
        );
        let medium = chrome::medium(13.5).family;
        assert!(
            app.ctx.fonts(|f| f.families().contains(&medium)),
            "the chrome's fonts are installed"
        );
        assert_eq!(
            app.ctx.global_style().spacing.button_padding,
            chrome::BUTTON_PADDING,
            "the chrome's style is applied"
        );
        // A second frame applies nothing new and acknowledges nothing.
        app.headless_frame(idle(2.0), frame_instant(2.0));
        let again = peer.sent();
        assert!(
            !again
                .iter()
                .any(|m| matches!(m, ClientMsg::FrameDone { .. })),
            "{again:?}"
        );
    }

    #[test]
    fn the_font_list_goes_to_an_open_settings_dialog_only() {
        let (mut app, _peer) = headless();
        let fonts = FontFamilies {
            monospace: vec!["Mono A".into()],
            all: vec!["Mono A".into(), "Sans B".into()],
        };
        assert!(!app.headless_font_families(fonts.clone()), "no dialog open");
        app.headless_run(Command::OpenSettings);
        assert!(app.headless_font_families(fonts.clone()));
        let Some(crate::app::Dialog::Settings(d)) = app.dialog.as_mut() else {
            panic!("the settings dialog is open");
        };
        assert_eq!(d.fonts, fonts);
    }
}
