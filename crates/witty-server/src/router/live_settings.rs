//! Settings that change while the server runs: the router's side of `ServerConfig::settings` and
//! `ServerConfig::live`.
//!
//! [`apply_settings`](Router::apply_settings) applies them, from `Router::new` and on each reload.
//! On a reload the router applies only the newest pending value. `status` replaces every engine's
//! thresholds (deadlines are computed from them on each tick, so running timers follow at once);
//! the rest is what terminals started later get, so a running terminal keeps what it started with.

use super::Router;
use crate::LiveSettings;

impl Router {
    /// One focused window supplies the desktop preference. Repeated
    /// reports, including reattach, do not produce additional notices.
    pub(super) fn set_desktop_theme(&mut self, w: witty_core::WindowId, light: Option<bool>) {
        if self.connections.get(w).is_some_and(|c| c.focus.focused) && self.terminals.light != light
        {
            self.terminals.light = light;
            self.refresh_colors();
        }
    }

    pub(super) fn colors_for(
        &self,
        t: witty_core::TerminalId,
    ) -> Option<witty_term::TerminalColors> {
        let selected = self
            .model
            .terminal(t)
            .and_then(|info| info.profile.as_deref())
            .and_then(|name| self.terminals.schemes.get(name));
        match (selected, self.terminals.light) {
            (Some(pair), Some(light)) => Some(pair[usize::from(!light)]),
            _ => self.terminals.base_colors,
        }
    }

    pub(super) fn refresh_colors(&mut self) {
        let ids: Vec<_> = self.terminals.ids().collect();
        for id in ids {
            if let Some(colors) = self.colors_for(id) {
                let _ = self.guarded_term(id, "set terminal colors", |io| io.set_colors(colors));
            }
        }
    }

    /// A reload: applies `first`, or a newer value already pending behind it.
    pub(super) fn apply_live(&mut self, first: LiveSettings) {
        let s = self.live.try_iter().last().unwrap_or(first);
        tracing::info!(
            shell = ?s.shell,
            scrollback = s.emulator.scrollback,
            kitty_keyboard = s.emulator.kitty_keyboard,
            grapheme_clustering = s.emulator.grapheme_clustering,
            shell_integration = s.shell_integration,
            "settings changed"
        );
        self.apply_settings(s);
    }

    /// Applies `s`, at start and on a reload. Every field is named, so a new
    /// one does not compile until it is applied here.
    pub(super) fn apply_settings(&mut self, s: LiveSettings) {
        let LiveSettings {
            shell,
            fallback_shells,
            emulator,
            shell_integration,
            status,
            helper_wanted,
            schemes,
            clipboard_writes,
            pause_after,
        } = s;
        self.messages.set_pause_after(pause_after);
        self.clipboard.writes = clipboard_writes;
        let shell_changed = self.terminals.shell_program() != shell.first().map(String::as_str);
        self.terminals
            .set_shells(shell, fallback_shells, emulator, shell_integration);
        if self.terminals.schemes != schemes || self.terminals.base_colors != emulator.colors {
            self.terminals.schemes = schemes;
            self.terminals.base_colors = emulator.colors;
            self.refresh_colors();
        }
        if shell_changed {
            self.shell_changed();
        }
        self.connections.forget_starts();
        self.status.set_thresholds(status);
        self.helper
            .file_wants_changed(helper_wanted, self.connections.has_windows(), self.now.at);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::time::Duration;

    use witty_core::StatusThresholds;
    use witty_protocol::AttachTo;
    use witty_pty::IntegrationDir;
    use witty_term::ports::{EmulatorSettings, SpawnSpec};

    use crate::router::test_support::{self, RouterHarness};
    use crate::{LiveSettings, ServerConfig};

    /// Settings that differ from [`test_support::config`]'s in every field.
    fn changed() -> LiveSettings {
        LiveSettings {
            shell: vec!["bash".into(), "-l".into()],
            fallback_shells: vec![vec!["zsh".into()]],
            emulator: EmulatorSettings {
                colors: None,
                scrollback: 77,
                kitty_keyboard: false,
                grapheme_clustering: true,
            },
            shell_integration: true,
            status: StatusThresholds {
                long_running: Duration::from_secs(1),
                ..StatusThresholds::default()
            },
            helper_wanted: true,
            schemes: std::collections::HashMap::new(),
            clipboard_writes: crate::ClipboardWrites::Ask,
            pause_after: 3,
        }
    }

    /// [`test_support::config`] with the integration scripts in `dir`, so
    /// a spec shows the `shell_integration` setting.
    fn config(dir: &IntegrationDir) -> ServerConfig {
        let mut cfg = test_support::config();
        cfg.integration_dir = Some(dir.clone());
        cfg
    }

    /// The spec of the first terminal `h` starts (window 1's), its shell
    /// integration nonce, which is random per terminal, written as `nonce`.
    fn first_spec(h: &mut RouterHarness) -> SpawnSpec {
        h.attach(1, AttachTo::Default);
        let specs = h.specs();
        assert_eq!(specs.len(), 1, "{specs:?}");
        let mut spec = specs[0].1.clone();
        for (k, v) in &mut spec.env {
            if k == "WITTY_SHELL_INTEGRATION_NONCE" {
                "nonce".clone_into(v);
            }
        }
        spec
    }

    /// One `apply_settings` serves the start and a reload: a router given
    /// settings at start and one sent them as a reload start the same terminal.
    #[test]
    fn the_settings_given_at_start_are_applied_as_a_reload_is() {
        let scripts = tempfile::tempdir().expect("scripts");
        let dir = witty_pty::install_shell_integration(scripts.path()).expect("install");
        let mut cfg = config(&dir);
        cfg.settings = changed();
        let mut at_start = RouterHarness::new(cfg);
        let mut reloaded = RouterHarness::new(config(&dir));
        reloaded.reload(changed(), RouterHarness::at(0));

        let given = first_spec(&mut at_start);
        let sent = first_spec(&mut reloaded);
        // The changed settings, not the defaults twice: bash was given
        // integration (its argv is rewritten to load the script).
        assert_eq!(given.shell[0], "bash");
        assert_ne!(given.shell, changed().shell, "{given:?}");
        assert_eq!(given.emulator, changed().emulator);
        assert_eq!(format!("{given:?}"), format!("{sent:?}"));
    }
}
