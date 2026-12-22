//! The settings the server applies: the status engine's thresholds, what the router takes at start and on each
//! reload, and the settings file's errors.

use std::time::Duration;

use witty_config::StatusSettings;
use witty_core::StatusThresholds;
use witty_server::{LiveSettings, shell_choice};
use witty_term::ports::EmulatorSettings;

/// The status engine's time limits from the `[status]` settings.
fn status_thresholds(s: &StatusSettings) -> StatusThresholds {
    let secs = |v: u32| Duration::from_secs(u64::from(v));
    StatusThresholds {
        long_running: secs(s.long_running_secs),
        quiet_after: secs(s.quiet_after_secs),
        busy_min: secs(s.busy_min_secs),
    }
}

fn terminal_colors(s: &witty_config::ColorScheme) -> witty_term::TerminalColors {
    let rgb = |witty_config::Rgb(r, g, b)| [r, g, b];
    witty_term::TerminalColors {
        foreground: rgb(s.foreground),
        background: rgb(s.background),
        cursor: rgb(s.cursor),
        selection: rgb(s.selection),
        palette: s.palette.map(rgb),
        light: s.name().ends_with("-light"),
    }
}

/// What the router applies of `s`, at start and on each reload.
pub(crate) fn live_settings(s: &witty_config::Settings) -> LiveSettings {
    let (shell, fallback_shells) = shell_choice(
        s.shell.clone(),
        witty_platform::login_shell(),
        std::env::var("SHELL").ok(),
    );
    LiveSettings {
        shell,
        fallback_shells,
        emulator: EmulatorSettings {
            colors: Some(terminal_colors(&s.colors)),
            scrollback: s.scrollback_lines,
            kitty_keyboard: s.keyboard.kitty_protocol,
        },
        shell_integration: s.shell_integration.enabled,
        status: status_thresholds(&s.status),
        helper_wanted: s.notifications.enabled || s.tray.enabled,
        schemes: s
            .profiles
            .iter()
            .filter_map(|p| {
                let [light, dark] = p.schemes.as_ref()?;
                Some((
                    p.name.clone(),
                    [
                        terminal_colors(&witty_config::scheme(light)?),
                        terminal_colors(&witty_config::scheme(dark)?),
                    ],
                ))
            })
            .collect(),
    }
}

/// Logs each error in the settings file at `warn`, with the key it cost
/// (the error's text carries its line and column).
pub(crate) fn warn_settings_errors(errors: &[witty_config::ConfigError]) {
    for e in errors {
        tracing::warn!(key = e.key().unwrap_or("(whole file)"), error = %e, "settings file error");
    }
}

/// The watcher's callback: every reload goes to the router. A key that
/// failed holds its running value in it; a file that is not TOML holds the
/// running settings whole.
pub(crate) fn forward_reloads(
    tx: crossbeam_channel::Sender<LiveSettings>,
) -> impl Fn(witty_config::Loaded) + Send + 'static {
    move |loaded| {
        let loaded = loaded.defer_builtin_default();
        warn_settings_errors(&loaded.errors);
        let _ = tx.send(live_settings(&loaded.settings));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_settings_maps_every_field() {
        let mut s = witty_config::Settings::default();
        s.shell = Some(vec!["/bin/zsh".into(), "-l".into()]);
        s.scrollback_lines = 321;
        s.keyboard.kitty_protocol = false;
        s.shell_integration.enabled = false;
        s.status.long_running_secs = 3;
        s.status.quiet_after_secs = 4;
        s.status.busy_min_secs = 5;
        s.notifications.enabled = false;
        s.tray.enabled = false;
        let live = live_settings(&s);
        assert_eq!(live.shell, vec!["/bin/zsh".to_owned(), "-l".to_owned()]);
        assert!(!live.fallback_shells.contains(&live.shell));
        assert!(live.fallback_shells.contains(&vec!["/bin/sh".to_owned()]));
        assert_eq!(live.emulator.scrollback, 321);
        assert!(!live.emulator.kitty_keyboard);
        assert!(!live.shell_integration);
        assert_eq!(live.status, status_thresholds(&s.status));
        assert_eq!(live.status.long_running, Duration::from_secs(3));
        assert!(!live.helper_wanted);
        // Either switch keeps the helper wanted.
        s.tray.enabled = true;
        assert!(live_settings(&s).helper_wanted);
        s.tray.enabled = false;
        s.notifications.enabled = true;
        assert!(live_settings(&s).helper_wanted);
    }

    #[test]
    fn a_bad_key_keeps_the_running_value() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let mut running = witty_config::Settings::default();
        running.shell = Some(vec!["/bin/zsh".into()]);
        let (tx, rx) = crossbeam_channel::unbounded();
        let on_change = forward_reloads(tx);
        // A bad `shell` costs only itself: the rest applies.
        std::fs::write(&path, "shell = []\nscrollback_lines = 99\n").expect("write");
        on_change(witty_config::load(&path, &running));
        let live = rx.try_recv().expect("a reload with an error still applies");
        assert_eq!(live.emulator.scrollback, 99, "the good key applies");
        assert_eq!(
            live.shell,
            vec!["/bin/zsh".to_owned()],
            "the running shell stays"
        );
        // A file that is not TOML changes nothing.
        std::fs::write(&path, "scrollback_lines = \n").expect("write");
        on_change(witty_config::load(&path, &running));
        let live = rx.try_recv().expect("a reload");
        assert_eq!(live.emulator.scrollback, running.scrollback_lines);
        assert_eq!(live.shell, vec!["/bin/zsh".to_owned()]);
    }
}
