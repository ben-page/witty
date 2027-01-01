//! [`ClientApp::new`]: the window's setup, one straight line over every field.

use std::sync::Arc;

use witty_render::{PaintStamp, RenderResources, RenderShared};

use witty_platform::NoKeyTap;

use crate::chrome;
use crate::device_loss::DeviceLoss;
use crate::focus_report::ReportedFocus;
use crate::input_router::KeyRouter;
use crate::key_mode::KeyMode;
use crate::key_tags::KeyTagger;
use crate::latency::{FrameStamps, FrameTrace};
use crate::menus::mode::MenuKeys;
use crate::mirror::Mirror;
use crate::new_button::NewShortcuts;
use crate::pointer::PointerState;
use crate::selection::SelectionState;
use crate::settings_state::SettingsState;

use super::{
    AppError, AppOptions, ClientApp, GridFit, ProfileState, ScratchUi, ShotState, activity, close,
    connection, dialog_slot, empty_window, help, link_worker, load_bindings, raise,
    render_changes::RenderChanges, see_through, toggle_only, windows, workspaces,
};

/// Whether the first connect may start a server: not for a relaunched window, whose older server hands its
/// terminals to a new one meanwhile.
pub(crate) fn first_start(relaunched: bool) -> crate::ServerStart {
    if relaunched {
        crate::ServerStart::Never
    } else {
        crate::ServerStart::IfNoneAnswers
    }
}

/// Before eframe or a handoff, look up built-ins needed to resolve this launch.
/// The wait, including connecting, is limited to six seconds. On failure
/// the usual fallback for a missing profile applies.
#[must_use]
pub fn installed_for_launch(
    loaded: &witty_config::Loaded,
    attach: &witty_protocol::AttachTo,
    profile: Option<&str>,
    relaunched: bool,
    connect: &crate::Connect,
) -> Option<witty_config::Installed> {
    if !loaded.uses_builtin_profiles || !launch_used(attach) {
        return None;
    }
    let unknown =
        profile.is_some_and(|name| !loaded.settings.profiles.iter().any(|p| p.name == name));
    let invalid_default = loaded
        .errors
        .iter()
        .any(|e| e.key() == Some("default_profile"));
    if !unknown && !invalid_default {
        return None;
    }
    crate::discovered::lookup(connect, first_start(relaunched))
}

impl ClientApp {
    /// Sets up the renderer and the window's state from `opts`. It does not
    /// connect: the composition root's connector does.
    ///
    /// # Errors
    /// [`AppError::NoWgpu`] if eframe runs without wgpu.
    // One straight-line setup of every field; splitting it would only scatter the borrows.
    #[allow(clippy::too_many_lines)]
    pub fn new(cc: &eframe::CreationContext<'_>, opts: AppOptions) -> Result<Self, AppError> {
        let ctx = cc.egui_ctx.clone();
        // Ctrl+Plus/Minus/0 are font-size shortcuts here, not egui zoom.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        // Before the first pass, so the window opens at its size.
        ctx.set_zoom_factor(chrome::ui_zoom(opts.settings.ui_font_size_px));
        chrome::install_fonts(&ctx);
        let chrome = chrome::chrome_colors(&opts.settings.colors);
        chrome::apply_style(&ctx, &chrome);
        let rs = cc.wgpu_render_state.as_ref().ok_or(AppError::NoWgpu)?;
        let gpu = rs.adapter.get_info();
        tracing::info!(
            adapter = %gpu.name,
            device_type = ?gpu.device_type,
            power_preference = ?opts.gpu_power.preference,
            power_source = opts.gpu_power.source.name(),
            "gpu adapter"
        );
        // What the window does with wgpu's errors (#309): a validation error is logged and panics
        // a debug build only; a lost device closes the window with a failure.
        let validation = witty_render::ValidationPolicy::for_build(cfg!(debug_assertions));
        rs.device
            .on_uncaptured_error(Arc::new(witty_render::uncaptured_error_handler(validation)));
        let device_loss = DeviceLoss::new(opts.failure);
        rs.device
            .set_device_lost_callback(witty_render::device_lost_callback(
                device_loss.on_lost(&ctx),
            ));
        let ppp = ctx.pixels_per_point();
        let s = &opts.settings;
        let mut shared = RenderShared::new(
            &rs.device,
            rs.target_format,
            &s.font,
            &s.emoji_font,
            &s.colors,
            ppp,
            // The desktop's monospace font, then fontconfig's, each as a family name to try.
            || witty_platform::MonospaceFamilies::ask().answer(),
        );
        shared.set_cursor_style(s.cursor.style);
        let (link_hover, link_armed) = chrome::link_colors(&chrome, s.colors.background);
        shared.set_link_colors(link_hover, link_armed);
        // Asked once, as the window opens: a display with no compositor would show an alpha
        // surface as black, so the window then draws opaque.
        let compositing = witty_platform::compositing(cc).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not tell whether the display composites windows");
            witty_platform::Compositing::Unknown
        });
        let transparent = see_through(s.window.opacity, compositing);
        if s.window.opacity < 1.0 && !transparent {
            tracing::info!("the display does not composite windows; drawing at opacity 1.0");
        }
        shared.set_opacity(if transparent { s.window.opacity } else { 1.0 });
        shared.set_unfocused_dim(s.panes.unfocused_dim);
        let cell_px = shared.cell_size();
        // One flag for the UI thread's trace: the paint stamp follows it.
        let frame_trace = FrameTrace::new(opts.latency_trace);
        let clock: fn() -> u64 = witty_platform::monotonic_ns;
        let paint_stamp = Arc::new(PaintStamp::new(frame_trace.on().then_some(clock)));
        let mut resources = RenderResources::new(shared);
        resources.set_paint_stamp(Arc::clone(&paint_stamp));
        rs.renderer.write().callback_resources.insert(resources);

        let profiles = ProfileState::load(s, opts.home.clone());
        let bindings = load_bindings(s);
        let new_shortcuts = NewShortcuts::new(&bindings);
        let toggle_only = toggle_only(&bindings);
        let settings_port = opts.settings_port;
        {
            let wake = ctx.clone();
            settings_port.set_wake(Box::new(move || wake.request_repaint()));
        }

        let empty = empty_window::EmptyWindow::new(&opts.attach);
        // Also for a connection made before the window (a launch's handoff), which sent the same launch: a refusal
        // is shown once the window is up.
        let first = profiles.resolved_launch(s, opts.first_profile.as_deref());
        // What this window attached, to run again after an upgrade or a restart it runs.
        let launch_request = launch_request(&opts.attach, first, opts.overview);
        let (rx, trace) = if let Some(pre) = opts.connection {
            let wake = ctx.clone();
            pre.conn
                .set_repaint(Box::new(move || wake.request_repaint()));
            (connection::connected(pre.conn), pre.trace)
        } else {
            let trace = Arc::new(FrameStamps::new(opts.latency_trace));
            let start = first_start(opts.relaunched);
            let rx = connection::spawn_connect(
                &opts.connect,
                opts.attach,
                launch_request.launch.clone(),
                opts.env.clone(),
                start,
                &ctx,
                &trace,
            );
            (rx, trace)
        };
        let server = connection::Server::Connecting(rx);
        // A window started from the desktop never ran the shell's startup files, where `$EDITOR` is often set.
        let ask_login_shell = opts.editor_env.visual.is_none() && opts.editor_env.editor.is_none();
        let mut app = Self {
            connect: opts.connect,
            client_env: opts.env,
            trace,
            frame_trace,
            paint_stamp,
            open_window: opts.open_window,
            files: opts.files.clone(),
            link_worker: link_worker::LinkWorker::spawn(
                opts.files,
                opts.desktop.clone(),
                opts.mounts,
                ask_login_shell,
                {
                    let ctx = ctx.clone();
                    move || ctx.request_repaint()
                },
            ),
            editor_env: opts.editor_env,
            login_shell: opts.login_shell,
            links: crate::links::LinkState::default(),
            link_pill: None,
            media: super::media::Media::default(),
            text_preview: super::text_preview::Preview::new(opts.desktop),
            link_press: false,
            image_press: None,
            target_menu: super::target_menu::TargetMenu::default(),
            server,
            chrome,
            toggle_only,
            bindings,
            new_shortcuts,
            settings: SettingsState::new(opts.settings, settings_port),
            profiles,
            settings_path: opts.settings_path,
            ppp,
            font_scale: ppp,
            cell_px,
            grid_limit: witty_render::GridLimit::of_device(&rs.device),
            render_changes: RenderChanges::default(),
            transparent,
            git: super::git::GitUi::default(),
            mirror: Mirror::default(),
            activity_outputs: activity::OutputCache::default(),
            messages: super::messages::MessagesUi::default(),
            seqs: Vec::new(),
            removed: Vec::new(),
            sent_hz: None,
            inbox: Vec::new(),
            events: Vec::new(),
            key_tags: KeyTagger::default(),
            tags: Vec::new(),
            units: Vec::new(),
            window_focus_lost: false,
            other_key_tap: Box::new(NoKeyTap),
            keys: KeyRouter::default(),
            dismissed_escape: false,
            ime: crate::ime::ImeUi::default(),
            ui_font: super::ui_font::UiFont::default(),
            system_fonts: crate::system_fonts::SystemFonts::start(),
            broadcast: None,
            reported_focus: ReportedFocus::default(),
            reading: super::accessibility::Reading::default(),
            selection: SelectionState::default(),
            shell: super::shell::Navigation::default(),
            pointer: PointerState::default(),
            next_request: 0,
            mode: KeyMode::Normal,
            menu: MenuKeys::default(),
            hint_light: crate::menus::hints::HintLight::default(),
            search: crate::search::SearchSlot::default(),
            scratch: ScratchUi::default(),
            windows: windows::WindowsUi::default(),
            witty_mode: opts.client_state.witty_mode,
            client_state: opts.client_state,
            client_state_store: opts.client_state_store,
            catalog: opts.catalog,
            client_state_newer: Arc::default(),
            dialog: dialog_slot::DialogSlot::empty(),
            about_icon: help::AboutIcon::default(),
            consent_queue: crate::consent::ConsentQueue::default(),
            held_asked: std::collections::HashSet::new(),
            notice: None,
            notice_is_opening: false,
            life: crate::window_life::WindowLife::default(),
            shot: ShotState::new(opts.screenshot),
            device_loss,
            debug_actions: opts.debug_actions,
            palette_sources: opts.palette_sources,
            graphics: super::graphics::Graphics::default(),
            grid_fit: opts.grid.map(|target| GridFit {
                target,
                asked_at: None,
                attempts: 0,
            }),
            was_in_use: false,
            workspaces: workspaces::WorkspacesUi::default(),
            closes: close::Closes::default(),
            toasts: crate::toast::Toasts::default(),
            overview: None,
            overview_list: crate::overview::ListOptions::default(),
            pending_overview: opts.overview,
            cut_retried: false,
            pending_refusal: launch_request.refusal.clone(),
            launch_request: Some(launch_request),
            request_in_flight: None,
            retry_request: None,
            empty,
            raise: raise::RaiseUi::default(),
            title: crate::window_title::WindowTitle::default(),
            title_bar: crate::title_bar::TitleBarUi::default(),
            upgrade: crate::upgrade::UpgradeUi::new(opts.handed),
            upgrader: opts.upgrade,
            ctx,
        };
        // Before the first frame, so the window appears with its title bar drawn.
        app.sync_title_bar(cc.winit_window());
        app.raise.follow_theme(&app.ctx, app.settings.get());
        app.take_startup_errors(opts.settings_errors);
        if let Some(refusal) = app.pending_refusal.clone() {
            app.note_refused_launch(Some(&refusal.error));
        }
        Ok(app)
    }
}

/// Whether a window that attaches as `attach` starts the first launch's terminal: only an attach that makes a
/// workspace does. A refused launch is noticed only then (#369 g).
fn launch_used(attach: &witty_protocol::AttachTo) -> bool {
    use witty_protocol::AttachTo;
    match attach {
        AttachTo::Default | AttachTo::NewWorkspace { .. } => true,
        AttachTo::Workspace(_)
        | AttachTo::Profiles
        | AttachTo::Overview
        | AttachTo::Tray { .. } => false,
        AttachTo::Handoff { request, .. } => launch_used(&request.attach_to()),
    }
}

/// What a window launched with `attach`, the first launch `first` (a refused one is left out) and `overview`
/// attached, as it runs again after an upgrade or a restart.
pub(super) fn launch_request(
    attach: &witty_protocol::AttachTo,
    first: Result<Option<witty_protocol::LaunchSpec>, super::bindings::LaunchRefusal>,
    overview: Option<witty_protocol::OverviewRequest>,
) -> super::connection::LaunchRequest {
    let (launch, refusal) = match first {
        Ok(launch) => (launch, None),
        Err(error) if launch_used(attach) => (None, Some(Arc::new(error))),
        Err(_) => (None, None),
    };
    super::connection::LaunchRequest {
        attach: attach.clone(),
        launch,
        refusal,
        overview,
    }
}

#[cfg(test)]
mod tests {
    use super::first_start;
    use crate::ServerStart;

    #[test]
    fn first_start_never_starts_a_server_for_a_relaunched_window() {
        assert_eq!(first_start(true), ServerStart::Never);
        assert_eq!(first_start(false), ServerStart::IfNoneAnswers);
    }

    #[test]
    fn a_launch_is_noticed_only_where_the_attach_can_use_it() {
        use super::launch_used;
        use witty_protocol::{AttachTo, HandoffRequest, WorkspaceId};
        let new_workspace = HandoffRequest::NewWorkspace { cwd_from: None };
        let cases = [
            ("Default", AttachTo::Default, true),
            (
                "NewWorkspace",
                AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None,
                },
                true,
            ),
            (
                "Workspace",
                AttachTo::Workspace(WorkspaceId::from(1)),
                false,
            ),
            ("Overview", AttachTo::Overview, false),
            ("Tray", AttachTo::Tray { launch_token: None }, false),
            ("Handoff Raise", handoff(HandoffRequest::Raise), true),
            ("Handoff NewWorkspace", handoff(new_workspace), true),
            (
                "Handoff Workspace",
                handoff(HandoffRequest::Workspace(WorkspaceId::from(1))),
                false,
            ),
        ];
        for (name, attach, used) in cases {
            assert_eq!(launch_used(&attach), used, "{name}");
        }
    }

    fn handoff(request: witty_protocol::HandoffRequest) -> witty_protocol::AttachTo {
        witty_protocol::AttachTo::Handoff {
            request,
            activation_token: None,
        }
    }

    #[test]
    fn a_window_keeps_what_it_was_launched_for() {
        use super::launch_request;
        use crate::app::bindings::ProfileState;
        use witty_config::Settings;
        use witty_protocol::{AttachTo, OverviewRequest};
        let mut s = Settings::default();
        s.profiles = witty_config::default_profiles();
        let state = ProfileState::load(&s, None);
        let named = "Claude Code here";
        let first = state.resolved_launch(&s, Some(named));
        let new_workspace = AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        };
        let request = launch_request(&new_workspace, first, Some(OverviewRequest::Show));
        assert_eq!(request.attach, new_workspace);
        assert_eq!(request.launch.expect("a launch").profile, named);
        assert_eq!(request.overview, Some(OverviewRequest::Show));

        let plain = launch_request(&AttachTo::Default, state.resolved_launch(&s, None), None);
        assert_eq!(plain.attach, AttachTo::Default);
        assert_eq!(plain.overview, None);
        assert_ne!(plain.launch.expect("the default launch").profile, named);
    }
}
