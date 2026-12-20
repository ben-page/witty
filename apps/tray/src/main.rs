//! `witty-tray`: the tray helper. The server starts it (a sibling of `witty-server`) when a window opens, and again
//! if it ends unsuccessfully (ADR-0026); its stderr is the server's. It attaches as the tray, shows desktop
//! notifications and the tray icon through Witty's own D-Bus client, and opens windows by starting the sibling
//! `witty`. It never starts a server: with none running it exits successfully.
//!
//! Settings: `[tray] enabled` and `[notifications]` follow the settings file live (the icon and the notification
//! client are dropped or started). With neither a notification client nor a tray icon (both disabled, or no
//! session bus) it says goodbye (`Detach`), so the server does not restart it. Every reload's errors go to the
//! service, which notifies when no window shows a workspace (the windows' own notice covers the rest).
//!
//! It exits unsuccessfully (so the server restarts it) when the session bus connection ends or when the server
//! sends a message it refuses; a server that hangs up, `WindowClosed` and a goodbye exit successfully.
//!
//! Log level: `WITTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`; default `warn`), to stderr.

mod click_token;
mod config_writer;
mod exit;
mod icons;
mod launch_token;
mod launcher;
mod logging;
mod services;
mod settings;

use std::process::ExitCode;
use std::time::{Instant, SystemTime};

use anyhow::Context;
use crossbeam_channel::{bounded, never, unbounded};
use witty_config::{NotificationSettings, Settings};
use witty_dbus::Connection;
use witty_platform::launch;
use witty_tray::{FileHints, Hints, Inputs, SettingsError, TrayService, connect_tray};

use crate::config_writer::FileConfigWriter;
use crate::exit::{EXIT_BUDGET, exit_code};
use crate::launcher::ProcessLauncher;
use crate::logging::init_tracing;
use crate::services::{
    EVENT_QUEUE, NotifierStarter, TrayStarter, notification_client, schedule_check, shown_record,
    start_tray,
};
use crate::settings::{settings_errors, warn_settings_errors};

fn main() -> anyhow::Result<ExitCode> {
    init_tracing();
    let config_path = witty_platform::config_path()?;
    let state_dir = witty_platform::state_dir()?;
    let loaded = witty_config::load(&config_path, &Settings::default()).defer_builtin_default();
    warn_settings_errors(&loaded.errors);
    let settings = loaded.settings;
    let stream = match witty_platform::connect() {
        Ok(s) => s,
        Err(e) => {
            tracing::info!(error = %e, "no server is running; nothing to do");
            return Ok(ExitCode::SUCCESS);
        }
    };
    let conn = connect_tray(stream, launch_token::from_env()).context("attach to the server")?;

    let bus = Connection::session(witty_platform::own_euid())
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
    let _watcher = witty_config::watch(&config_path, settings.clone(), move |loaded| {
        let loaded = loaded.defer_builtin_default();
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
    )
    .with_settings_errors(settings_errors(&loaded.errors))
    .with_click_token(click_token::from_env());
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
        &SystemTime::now,
        &witty_platform::next_local_midnight,
    );
    // The writer ends once the service's sender is gone; give a last `Detach` the time to go out, within what is
    // left of the exit budget.
    let _ = conn
        .flushed
        .recv_timeout(exit_by.saturating_duration_since(Instant::now()));
    // The reader says why it stopped before `incoming` closes, which is what ended the loop.
    Ok(exit_code(ended, conn.read_end.try_recv().ok()))
}
