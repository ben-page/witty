//! What the composition root hands the app, and the window options it starts with: [`AppOptions`] and its parts,
//! [`first_launch`], [`native_options`] and [`AppError`]. All of it is public through `crate::app`.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use witty_config::{Action, Settings};
use witty_core::{ClientState, ClientStateStore};
use witty_platform::{Compositing, Desktop, MountTable};
use witty_preview::FileReader;
use witty_protocol::{AttachTo, CapError, ClientEnv, LaunchSpec, OverviewRequest};

use super::bindings::ProfileState;
use crate::conn::Connect;
use crate::device_loss::WindowFailure;
use crate::gpu::GpuPower;
use crate::palette::PaletteSource;
use crate::settings_port::SettingsPort;
use crate::upgrade::{Handed, UpgradePort};
use crate::window_target::WindowTarget;

/// Opens a window as a new client process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowLaunch {
    /// What the new window shows.
    pub target: WindowTarget,
    /// The windowing system's activation token, handed to the new process so
    /// the compositor gives its window focus; `None` if none arrived in time
    /// (or the answer broke the token rule).
    pub activation_token: Option<witty_platform::ActivationToken>,
}

/// Starts a new client process for a [`WindowLaunch`]; the UI spawns no
/// process itself. It may block (the adapter checks the binary and `fork`s and
/// `exec`s), so the window calls it on its link worker's launch thread, never the UI
/// thread; only the launches still queued when the window exits are opened on
/// the exiting thread, as no frame follows (ADR-0053).
pub type OpenWindow = Arc<dyn Fn(WindowLaunch) -> io::Result<()> + Send + Sync>;

/// `$VISUAL` and `$EDITOR` as the client process sees them; read once in the
/// composition root, since the UI reads no environment itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorVars {
    /// `$VISUAL`.
    pub visual: Option<String>,
    /// `$EDITOR`.
    pub editor: Option<String>,
}

/// Writes the `--screenshot` image; the UI writes no file itself. It blocks
/// (the adapter creates the file and encodes the PNG), so the window calls it
/// on its link worker thread, never the UI thread (ADR-0053).
pub type SaveScreenshot = Arc<dyn Fn(&egui::ColorImage) -> io::Result<()> + Send + Sync>;

/// Saves a screenshot (debug option `--screenshot`).
pub struct Screenshot {
    /// How long after start to take it.
    pub after: Duration,
    /// Called once with the image, on the window's link worker thread; the
    /// window closes once it has returned, whether it saved or failed.
    pub save: SaveScreenshot,
}

/// What the composition root hands the app.
pub struct AppOptions {
    /// The config file's path, for the Open config.toml launch; the window never opens it
    /// itself (`settings_port` does the file work).
    pub settings_path: PathBuf,
    /// The settings loaded at start.
    pub settings: Settings,
    /// The settings file's thread, as the window reaches it: saves, reads and
    /// the watch's reloads. The composition root builds the adapter; the
    /// window starts no thread and no watch of its own.
    pub settings_port: Box<dyn SettingsPort>,
    /// The user's home folder, read once by the composition root: where a
    /// profile's `~` goes and what the Overview shows as `~`.
    pub home: Option<String>,
    /// The user's login shell from the user database, read once by the
    /// composition root: what a blank `shell` runs, named in the settings
    /// dialog. `None`: unknown.
    pub login_shell: Option<String>,
    /// Every error in the settings file at start (each `ConfigError`'s
    /// text and key, in file order): each cost its key, which runs on its default.
    /// Empty: the file loaded whole.
    pub settings_errors: Vec<crate::SettingsFileError>,
    /// Connects the window (and its restarts), starting the server when none
    /// is running; called on a background thread. The window never connects
    /// itself.
    pub connect: Connect,
    /// Take a screenshot and close (debugging and GUI checks).
    pub screenshot: Option<Screenshot>,
    /// Shortcut actions to run once the first screen arrives (debugging and
    /// GUI checks).
    pub debug_actions: Vec<Action>,
    /// Size the window once at start so the first pane holds exactly this
    /// many `(cols, rows)` (benchmarks compare terminals at one grid size).
    pub grid: Option<(u16, u16)>,
    /// The workspace this window opens. A restart after a lost server always
    /// attaches by default: the old server's ids mean nothing.
    /// `AttachTo::Overview` opens a window with no workspace, showing only
    /// the Overview (pass `overview` too).
    pub attach: AttachTo,
    /// Open the Overview for this request once connected (`witty
    /// --overview`); `None`: closed.
    pub overview: Option<OverviewRequest>,
    /// Extra command palette entries, after the built-in actions. Empty
    /// unless the composition root registers some.
    pub palette_sources: Vec<Box<dyn PaletteSource>>,
    /// Preferences remembered across launches (the scratch terminal's
    /// height), loaded before the window opens.
    pub client_state: ClientState,
    /// Saves [`ClientState`] when it changes; called off the UI thread.
    pub client_state_store: Arc<dyn ClientStateStore>,
    /// Global workspace folders and scans. Called only on a worker thread.
    pub catalog: witty_core::CatalogPort,
    /// Opens a window as a new client process (when the server asks, for
    /// Move Tab to New Window or a tab dropped outside every window).
    pub open_window: OpenWindow,
    /// Opens addresses, files and programs on the desktop (Help › User Guides;
    /// opened links), on the window's link worker; the UI thread spawns no
    /// process itself.
    pub desktop: Arc<dyn Desktop>,
    /// `$VISUAL` and `$EDITOR`, for opening a link's file in an editor.
    pub editor_env: EditorVars,
    /// Checks and sniffs a link's file (on the window's link worker, never the UI thread).
    pub files: Arc<dyn FileReader>,
    /// The mounts this process sees: when the check of a hovered file hangs, the files on its mount are refused until
    /// it returns. Read on a thread of the link worker's, only after a check hung.
    pub mounts: Arc<dyn MountTable>,
    /// The profile this window's first tab runs (a window opened by New Tab
    /// with `new_terminal = "window"`); `None`, or a name no profile has:
    /// the default profile.
    pub first_profile: Option<String>,
    /// Log the latency split trace's client half: each update's arrival and
    /// drawn frame, at `info` on target `witty_latency`
    /// (`WITTY_LATENCY_TRACE=1`; see [`crate::latency`]).
    pub latency_trace: bool,
    /// A connection already attached as this window (a single window mode
    /// launch that found no window to hand off to, see `crate::handoff`);
    /// `None`: the window connects (starting the server if needed) with
    /// `attach`, which must then be the same target.
    pub connection: Option<crate::handoff::PreConnected>,
    /// This client's session variables, sent with every attach (this window's connect and its restarts). The
    /// composition root reads them from the process environment; this crate does not.
    pub env: ClientEnv,
    /// Set when the window closes because it failed (its GPU device was lost); the composition
    /// root keeps a clone and exits non-zero when it is set.
    pub failure: WindowFailure,
    /// The power preference this window's adapter was requested with (the one given to
    /// [`native_options`]), logged with the adapter it got.
    pub gpu_power: GpuPower,
    /// The keeper, the starter and the `exec`, for upgrades (ADR-0037); [`NoUpgrade`](crate::NoUpgrade) where
    /// there are none.
    pub upgrade: Arc<dyn UpgradePort>,
    /// This window replaced an older build's in an upgrade (`--relaunched`): its first connect waits for the new
    /// server and never starts one ([`crate::ServerStart::Never`]).
    pub relaunched: bool,
    /// The clipboard and primary-selection text the replaced window handed over (`--clipboard-fd`), set once the
    /// window is drawn if it is not set already.
    pub handed: Option<Handed>,
}

/// The launch for a window's first workspace: the profile named
/// `first_profile` if there is one, else the default profile's (what a window
/// opened with these settings starts; a launch's handoff sends it before the
/// window exists).
///
/// `home` is the user's home folder, for a profile that starts in `~`.
///
/// # Errors
/// The profile's launch is over a wire cap (refused, never cut; see `crate::profiles::launch_spec`).
pub fn first_launch(
    settings: &Settings,
    first_profile: Option<&str>,
    home: Option<&str>,
) -> Result<Option<LaunchSpec>, CapError> {
    ProfileState::load(settings, home.map(str::to_owned)).first_launch(settings, first_profile)
}

/// The notice for a launch refused at a wire cap: the wording every UI refusal of a launch uses.
pub(crate) fn not_launched(e: &CapError) -> String {
    format!("Not launched: {e}")
}

/// Window options the app relies on: the wgpu renderer, the app id and icon
/// that tie the window to `witty.desktop`, and egui's
/// clipboard shortcuts turned off so Ctrl+C, Ctrl+V and Ctrl+X reach the
/// shell as keys (copy and paste are Ctrl+Shift+C/V, see `KeyRouter`), and
/// eframe's system font fallback off: the window installs its own, guarded
/// (`system_fonts`).
///
/// `transparent` creates the window with an alpha surface: pass `true` only when
/// `[window] opacity` is below 1.0 at start, as an opaque surface is cheaper for the compositor.
/// `gpu` is the power preference the window's adapter is requested with (see [`GpuPower`]);
/// the rest of the wgpu setup is egui-wgpu's default.
#[must_use]
pub fn native_options(transparent: bool, gpu: GpuPower) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([240.0, 160.0])
        // winit's X11 activation token panics when it cannot read `_NET_WM_NAME` as UTF-8: the title is set here,
        // before any token request.
        .with_title(crate::window_title::APP_TITLE)
        .with_app_id(witty_platform::APP_ID)
        .with_transparent(transparent);
    if let Some(icon) = crate::icon::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport,
        clipboard_shortcuts: false,
        // The window installs the system font provider itself, guarded (`system_fonts`).
        system_font_fallback: false,
        wgpu_options: egui_wgpu::WgpuConfiguration {
            wgpu_setup: crate::gpu::wgpu_setup(gpu),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Whether a window shows the desktop through its default background: opacity below 1.0 (NaN is
/// not below 1.0, as the renderer reads it) on a display not known to lack compositing. Without
/// a compositor the alpha surface would show black, so such a window draws opaque.
pub(crate) fn see_through(opacity: f32, compositing: Compositing) -> bool {
    opacity < 1.0 && compositing != Compositing::NotComposited
}

/// Why the app could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AppError {
    /// eframe was not started with the wgpu renderer.
    #[error("the wgpu renderer is required")]
    NoWgpu,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A power preference from the setting, for tests that need one.
    fn low_power() -> GpuPower {
        GpuPower::resolve(None, witty_config::PowerPreference::Low)
    }

    #[test]
    fn only_a_display_that_may_composite_sees_through() {
        assert!(see_through(0.8, Compositing::Composited));
        assert!(see_through(0.8, Compositing::Unknown));
        assert!(!see_through(0.8, Compositing::NotComposited));
        assert!(!see_through(1.0, Compositing::Composited));
        assert!(!see_through(f32::NAN, Compositing::Composited));
        assert!(!see_through(0.1, Compositing::NotComposited));
    }

    #[test]
    fn native_options_open_at_1280_by_800() {
        assert_eq!(
            native_options(false, low_power()).viewport.inner_size,
            Some(egui::vec2(1280.0, 800.0))
        );
        assert_eq!(
            native_options(true, low_power()).viewport.inner_size,
            Some(egui::vec2(1280.0, 800.0))
        );
    }

    #[test]
    fn native_options_leave_ctrl_c_to_the_terminal() {
        // On, the platform would send a copy event for Ctrl+C and no key.
        assert!(!native_options(false, low_power()).clipboard_shortcuts);
    }

    #[test]
    fn native_options_request_the_adapter_with_the_chosen_preference() {
        use egui_wgpu::wgpu::PowerPreference as Wgpu;
        for preference in [Wgpu::LowPower, Wgpu::HighPerformance, Wgpu::None] {
            let gpu = GpuPower {
                preference,
                source: crate::gpu::PowerSource::Env,
            };
            let native = native_options(false, gpu);
            let egui_wgpu::WgpuSetup::CreateNew(setup) = native.wgpu_options.wgpu_setup else {
                panic!("a new wgpu setup");
            };
            assert_eq!(setup.power_preference, preference);
            assert_eq!(native.renderer, eframe::Renderer::Wgpu);
        }
    }
}
