//! `jetty-tray`: the tray helper. The server starts it (a sibling of `jetty-server`) when a window opens, and again
//! if it ends unsuccessfully (ADR-0026); its stderr is the server's. It attaches as the tray, shows desktop
//! notifications and the tray icon through Jetty's own D-Bus client, and opens windows by starting the sibling
//! `jetty`. It never starts a server: with none running it exits successfully.
//!
//! Settings: `[tray] enabled` and `[notifications]` follow the settings file live (the icon and the notification
//! client are dropped or started). With neither a notification client nor a tray icon (both disabled, or no
//! session bus) it says goodbye (`Detach`), so the server does not restart it. Every reload's errors go to the
//! service, which notifies when no window shows a workspace (the windows' own notice covers the rest).
//!
//! It exits unsuccessfully (so the server restarts it) when the session bus connection ends or when the server
//! sends a message it refuses; a server that hangs up, `WindowClosed` and a goodbye exit successfully.
//!
//! Log level: `JETTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`; default `warn`), to stderr.

use std::io::Cursor;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context;
use crossbeam_channel::{Sender, bounded, never, unbounded};
use jetty_config::{NotificationSettings, SettingChange, Settings};
use jetty_dbus::{AppIdentity, Connection, Notifications};
use jetty_platform::ActivationToken;
use jetty_platform::launch::{self, LaunchTarget};
use jetty_protocol::{OverviewRequest, OverviewView};
use jetty_tray::{
    ConfigWriter, Ended, FileHints, FileShown, Hints, Inputs, Launch, Launcher, MaybeRecording,
    MenuState, NotificationClient, ProcessKey, ReadEnd, ServiceCheck, SettingsError, ShownRecord,
    SniTray, Starter, TrayError, TrayEvent, TrayService, check_services, connect_tray, tray_model,
};

/// How long after start the desktop services are checked (a panel or notification daemon started with the
/// session may come up after the helper).
const CHECK_DELAY: Duration = Duration::from_secs(3);
/// The most desktop events (a notification client's, the tray item's) waiting for the service loop.
const EVENT_QUEUE: usize = 256;
/// How long the helper's exit may take once the loop has ended: closing the notifications on screen and sending
/// the last messages to the server share it.
const EXIT_BUDGET: Duration = Duration::from_secs(2);
/// The tray icon, full colour, at each size it is sent in; the needs-you count is painted into these (#356).
const ICONS: [(u32, &[u8]); 3] = [
    (
        22,
        include_bytes!("../../../assets/icons/hicolor/22x22/apps/jetty.png"),
    ),
    (
        24,
        include_bytes!("../../../assets/icons/hicolor/24x24/apps/jetty.png"),
    ),
    (
        32,
        include_bytes!("../../../assets/icons/hicolor/32x32/apps/jetty.png"),
    ),
];

/// Who the helper is on the desktop: the installed icon notifications carry, the desktop entry (`jetty.desktop`),
/// and the label of a notification's click.
fn identity() -> AppIdentity {
    AppIdentity {
        name: "Jetty".into(),
        notification_icon: "jetty".into(),
        desktop_entry: "jetty".into(),
        item_id: "jetty".into(),
        item_title: "Jetty".into(),
        click_label: "Show".into(),
    }
}

fn init_tracing() {
    let level = std::env::var("JETTY_LOG")
        .ok()
        .and_then(|v| v.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::WARN);
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .with_thread_names(true)
        .init();
}

/// `png` as a square RGBA pixmap (R G B A per pixel, row by row), as the tray's model holds pixels.
fn rgba_pixmap(png: &[u8]) -> anyhow::Result<(u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut rgba = vec![0; reader.output_buffer_size().context("image too large")?];
    let info = reader.next_frame(&mut rgba)?;
    anyhow::ensure!(
        info.color_type == png::ColorType::Rgba && info.width == info.height,
        "the icon is not a square RGBA image"
    );
    rgba.truncate(info.buffer_size());
    Ok((info.width, rgba))
}

/// The embedded icons, decoded once; an icon that does not decode is left out (logged).
fn icon_pixmaps() -> Vec<(u32, Vec<u8>)> {
    ICONS
        .iter()
        .filter_map(|(size, png)| {
            rgba_pixmap(png)
                .inspect_err(
                    |e| tracing::warn!(error = %e, size, "an embedded icon did not decode"),
                )
                .ok()
        })
        .collect()
}

/// `what` as the client's command line says it; `None` for a workspace id 0, which no server issues and the client
/// refuses.
fn launch_target(what: &Launch) -> Option<LaunchTarget> {
    Some(match what {
        Launch::AttachWorkspace(ws) => LaunchTarget::Workspace((ws.0 != 0).then_some(ws.0)?),
        Launch::NewWorkspace => LaunchTarget::NewWorkspace {
            cwd_from: None,
            profile: None,
            name: None,
        },
        Launch::Overview(request) => LaunchTarget::Overview {
            confirm_quit_all: *request == OverviewRequest::ConfirmQuitAll,
        },
    })
}

/// Starts windows as `jetty` processes (the sibling of this executable, else from `PATH`) with the activation token,
/// if it is a valid one; a detached thread reaps each, so none lingers as a zombie.
struct ProcessLauncher {
    exe: PathBuf,
}

impl Launcher for ProcessLauncher {
    fn launch(&self, what: Launch, token: Option<String>) -> std::io::Result<()> {
        let target = launch_target(&what).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "no window opens on workspace 0",
            )
        })?;
        // Checked here, whatever the caller did: an invalid token never reaches a child's environment.
        let token = token.as_deref().and_then(ActivationToken::new);
        launch::spawn_reaped(
            launch::command(&self.exe, &target, token.as_ref()),
            "jetty-tray-reap",
        )
    }
}

/// Writes the settings file.
struct FileConfigWriter {
    path: PathBuf,
}

impl ConfigWriter for FileConfigWriter {
    fn hide_permanently(&self) -> Result<(), TrayError> {
        let saved = jetty_config::write_setting(&self.path, &SettingChange::TrayEnabled(false))?;
        if let jetty_config::Saved::Unlocked(reason) = saved {
            tracing::warn!(
                path = %self.path.display(),
                reason = %reason,
                "settings saved without the lock; a concurrent Jetty save may be lost"
            );
        }
        Ok(())
    }
}

/// The next local midnight as an `Instant`.
fn next_midnight() -> Option<Instant> {
    let now = SystemTime::now();
    let at = jetty_platform::next_local_midnight(now)?;
    Some(Instant::now() + at.duration_since(now).ok()?)
}

/// The tray item, started with the empty menu and the icons; `None` (logged) when it cannot start.
fn start_tray(bus: &Connection, events: Sender<TrayEvent>) -> Option<SniTray> {
    let model = tray_model(&OverviewView::default(), &MenuState::default()).0;
    SniTray::start(bus, &identity(), &icon_pixmaps(), model, events)
        .inspect_err(|e| tracing::warn!(error = %e, "could not start the tray icon"))
        .ok()
}

/// The notifier a client shows through: the bus's, or the bus's keeping the record of what is on screen (none
/// when the record could not be placed).
type TrayNotifier = MaybeRecording<Notifications>;

/// A notification client on `bus` with its own events channel; `None` (logged) when it cannot start. Its shows
/// are kept in `record`, if there is one.
fn notification_client(
    bus: &Connection,
    record: Option<&ShownRecord>,
) -> Option<NotificationClient<TrayNotifier>> {
    let (events_tx, events) = bounded(EVENT_QUEUE);
    Notifications::new(bus, &identity(), events_tx)
        .inspect_err(|e| tracing::warn!(error = %e, "could not start notifications"))
        .ok()
        .map(|notifier| {
            NotificationClient::new(notifier, events)
                .map_notifier(|notifier| MaybeRecording::new(notifier, record))
        })
}

/// The record of the notifications on screen, kept in the runtime folder: it ends with the login session, as the
/// bus names and ids it holds do (a unique bus name is reused in the next session). One file per helper process,
/// named by its pid and start time. `None` (logged once) when the folder or this process's identity is
/// unavailable: the helper then runs without a record.
fn shown_record() -> Option<ShownRecord> {
    let dir = jetty_platform::runtime_dir()
        .inspect_err(|e| {
            tracing::warn!(error = %e, "no runtime folder: notifications left on screen by a crash will not be closed");
        })
        .ok()?;
    let Some(me) = process_key(std::process::id()) else {
        tracing::warn!(
            "this process's identity is unreadable: notifications left on screen by a crash will not be closed"
        );
        return None;
    };
    let alive = |k: ProcessKey| process_key(k.pid) == Some(k);
    Some(ShownRecord::new(Box::new(FileShown::new(
        dir.join("tray-notifications.d"),
        me,
        alive,
    ))))
}

/// The running process `pid`, with when it started; `None` when it is gone.
fn process_key(pid: u32) -> Option<ProcessKey> {
    jetty_platform::proc_identity(pid).map(|p| ProcessKey {
        pid,
        started: p.start_ticks,
    })
}

/// Starts a notification client on the session bus when the settings file turns notifications on.
struct NotifierStarter {
    bus: Connection,
    record: Option<ShownRecord>,
}

impl Starter<NotificationClient<TrayNotifier>> for NotifierStarter {
    fn start(&self) -> Option<NotificationClient<TrayNotifier>> {
        notification_client(&self.bus, self.record.as_ref())
    }
}

/// Starts the tray icon on the session bus when the settings file turns it on.
struct TrayStarter {
    bus: Connection,
    events: Sender<TrayEvent>,
}

impl Starter<SniTray> for TrayStarter {
    fn start(&self) -> Option<SniTray> {
        start_tray(&self.bus, self.events.clone())
    }
}

/// Sends the desktop-services check once, [`CHECK_DELAY`] after start, from its own thread.
fn schedule_check(bus: Connection, check: Sender<ServiceCheck>) {
    let spawned = thread::Builder::new()
        .name("jetty-tray-check".into())
        .spawn(move || {
            thread::sleep(CHECK_DELAY);
            let _ = check.send(check_services(&bus));
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "could not start the desktop-services check");
    }
}

/// Whether the helper ends successfully. Unsuccessfully (so the server restarts it, ADR-0026) when the session
/// bus connection ended, or when the server connection ended because its reader refused a message. A server
/// that hangs up, `WindowClosed` and a goodbye are successful. `read` is only looked at when the loop ended
/// because the server connection did.
fn succeeded(ended: Ended, read: Option<ReadEnd>) -> bool {
    match ended {
        Ended::BusLost => false,
        Ended::ServerGone => read != Some(ReadEnd::Refused),
        Ended::ServerClosed | Ended::Goodbye => true,
    }
}

/// The exit code for [`succeeded`], with the reason logged when it is a failure.
fn exit_code(ended: Ended, read: Option<ReadEnd>) -> ExitCode {
    if succeeded(ended, read) {
        ExitCode::SUCCESS
    } else {
        tracing::warn!(
            ?ended,
            ?read,
            "exiting unsuccessfully so the server restarts the helper"
        );
        ExitCode::FAILURE
    }
}

/// Logs each error in the settings file at `warn`, with the key it cost
/// (the error's text carries its line and column).
fn warn_settings_errors(errors: &[jetty_config::ConfigError]) {
    for e in errors {
        tracing::warn!(key = e.key().unwrap_or("(whole file)"), error = %e, "settings file error");
    }
}

/// Each error as the settings notice knows it.
fn settings_errors(errors: &[jetty_config::ConfigError]) -> Vec<SettingsError> {
    errors.iter().map(SettingsError::from).collect()
}

fn main() -> anyhow::Result<ExitCode> {
    init_tracing();
    let config_path = jetty_platform::config_path()?;
    let state_dir = jetty_platform::state_dir()?;
    let loaded = jetty_config::load(&config_path, &Settings::default());
    warn_settings_errors(&loaded.errors);
    let settings = loaded.settings;
    let stream = match jetty_platform::connect() {
        Ok(s) => s,
        Err(e) => {
            tracing::info!(error = %e, "no server is running; nothing to do");
            return Ok(ExitCode::SUCCESS);
        }
    };
    let conn = connect_tray(stream).context("attach to the server")?;

    let bus = Connection::session(jetty_platform::own_euid())
        .inspect_err(
            |e| tracing::warn!(error = %e, "no session bus: no notifications or tray icon"),
        )
        .ok();
    let bus_closed = bus.as_ref().map_or_else(never, Connection::closed);
    let (tray_tx, tray) = bounded(EVENT_QUEUE);
    let (check_tx, check) = bounded(1);
    let record = shown_record();
    let notifier = bus
        .as_ref()
        .filter(|_| settings.notifications.enabled)
        .and_then(|b| notification_client(b, record.as_ref()));
    let icon = bus
        .as_ref()
        .filter(|_| settings.tray.enabled)
        .and_then(|b| start_tray(b, tray_tx.clone()));
    let starters = bus.clone().map(|b| {
        (
            NotifierStarter {
                bus: b.clone(),
                record: record.clone(),
            },
            TrayStarter {
                bus: b,
                events: tray_tx,
            },
        )
    });
    if let Some(b) = bus {
        schedule_check(b, check_tx);
    }

    let (settings_tx, settings_rx) = unbounded::<NotificationSettings>();
    let (enabled_tx, enabled_rx) = unbounded::<(bool, bool)>();
    let (errors_tx, errors_rx) = unbounded::<Vec<SettingsError>>();
    // Every reload applies: a key that failed holds its running value.
    let _watcher = jetty_config::watch(&config_path, settings.clone(), move |loaded| {
        warn_settings_errors(&loaded.errors);
        // Every reload, clean ones included: a clean one withdraws the notice.
        let _ = errors_tx.send(settings_errors(&loaded.errors));
        let s = loaded.settings;
        let _ = enabled_tx.send((s.notifications.enabled, s.tray.enabled));
        let _ = settings_tx.send(s.notifications);
    })
    .inspect_err(|e| tracing::warn!(error = %e, "settings will not follow the file"))
    .ok();

    let hints_path = state_dir.join("tray-hints");
    let mut service = TrayService::new(
        notifier,
        icon,
        ProcessLauncher {
            exe: launch::sibling_binary(launch::CLIENT_PROGRAM),
        },
        FileConfigWriter {
            path: config_path.clone(),
        },
        settings.notifications,
        Hints::load(&hints_path),
        Box::new(FileHints::new(hints_path)),
    );
    service = service.with_settings_errors(settings_errors(&loaded.errors));
    if let Some(record) = record {
        service = service.with_shown_record(record);
    }
    if let Some((notifier, tray)) = starters {
        service = service.with_starters(notifier, tray);
    }
    let (ended, exit_by) = service.with_exit_wait(EXIT_BUDGET).run_timed(
        conn.out,
        Inputs {
            server: conn.incoming,
            tray,
            settings: settings_rx,
            enabled: enabled_rx,
            check,
            bus_closed,
            settings_errors: errors_rx,
        },
        &Instant::now,
        &next_midnight,
    );
    // The writer ends once the service's sender is gone; give a last `Detach` the time to go out, within what is
    // left of the exit budget.
    let _ = conn
        .flushed
        .recv_timeout(exit_by.saturating_duration_since(Instant::now()));
    // The reader says why it stopped before `incoming` closes, which is what ended the loop.
    Ok(exit_code(ended, conn.read_end.try_recv().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_protocol::WorkspaceId;

    #[test]
    fn a_process_key_names_a_running_process_only() {
        let me = process_key(std::process::id()).expect("this process is running");
        assert_eq!(process_key(me.pid), Some(me), "the same process each time");
        // A child that has ended and been reaped is gone.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert_eq!(process_key(pid), None);
        // A key whose start does not match is another process: the pid was reused.
        let reused = ProcessKey {
            started: me.started + 1,
            ..me
        };
        assert_ne!(process_key(reused.pid), Some(reused));
    }

    #[test]
    fn the_identity_is_jettys() {
        assert_eq!(
            identity(),
            AppIdentity {
                name: "Jetty".into(),
                notification_icon: "jetty".into(),
                desktop_entry: "jetty".into(),
                item_id: "jetty".into(),
                item_title: "Jetty".into(),
                click_label: "Show".into(),
            },
            "the names the installed icons, desktop entry and earlier releases use"
        );
    }

    #[test]
    fn exit_code_follows_why_the_helper_ended() {
        let reads = [None, Some(ReadEnd::Closed), Some(ReadEnd::Refused)];
        for read in reads {
            assert!(!succeeded(Ended::BusLost, read), "bus lost, {read:?}");
            assert!(
                succeeded(Ended::ServerClosed, read),
                "WindowClosed, {read:?}"
            );
            assert!(succeeded(Ended::Goodbye, read), "goodbye, {read:?}");
        }
        assert!(succeeded(Ended::ServerGone, None));
        assert!(
            succeeded(Ended::ServerGone, Some(ReadEnd::Closed)),
            "a hang-up"
        );
        assert!(
            !succeeded(Ended::ServerGone, Some(ReadEnd::Refused)),
            "a refusal"
        );
    }

    #[test]
    fn launches_map_to_launch_targets() {
        assert_eq!(
            launch_target(&Launch::AttachWorkspace(WorkspaceId::from(7))),
            Some(LaunchTarget::Workspace(7))
        );
        assert_eq!(
            launch_target(&Launch::NewWorkspace),
            Some(LaunchTarget::NewWorkspace {
                cwd_from: None,
                profile: None,
                name: None,
            })
        );
        for (request, confirm_quit_all) in [
            (OverviewRequest::Show, false),
            (OverviewRequest::ConfirmQuitAll, true),
        ] {
            assert_eq!(
                launch_target(&Launch::Overview(request)),
                Some(LaunchTarget::Overview { confirm_quit_all })
            );
        }
        // Id 0 is no workspace: the client refuses it, so it is never produced.
        assert_eq!(
            launch_target(&Launch::AttachWorkspace(WorkspaceId::from(0))),
            None
        );
    }

    #[test]
    fn embedded_icons_decode_to_rgba() {
        let icons = icon_pixmaps();
        assert_eq!(
            icons.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
            [22, 24, 32]
        );
        for (size, rgba) in &icons {
            assert_eq!(rgba.len(), (size * size * 4) as usize);
            let centre = ((size / 2 * size + size / 2) * 4) as usize;
            assert_eq!(
                rgba[centre + 3],
                255,
                "{size} px: opaque at its centre (alpha last; the tray converts to the item's order)"
            );
        }
    }

    #[test]
    fn settings_errors_are_the_errors_in_file_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "no_such_key = 1\nanother_bad_key = 2\n").expect("write");
        let loaded = jetty_config::load(&path, &Settings::default());
        assert_eq!(loaded.errors.len(), 2, "two bad keys, two errors");
        let texts: Vec<String> = settings_errors(&loaded.errors)
            .iter()
            .map(|e| e.text().to_owned())
            .collect();
        assert_eq!(
            texts,
            [
                "1:1: unknown setting `no_such_key`; it is ignored",
                "2:1: unknown setting `another_bad_key`; it is ignored",
            ],
            "each error with its place and without the path, in file order"
        );
    }
}
