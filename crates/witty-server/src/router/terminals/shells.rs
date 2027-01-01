//! What a new terminal runs: the shell, the shells to fall back on, the
//! emulator settings and the shell integration, and the specs built from them.

use std::collections::VecDeque;

use witty_pty::{Injected, IntegrationDir, prepare_shell, wrap_in_shell};

use witty_term::ports::{EmulatorSettings, SpawnSpec};

use crate::router::INITIAL_SIZE;

/// The emulator and shell settings of new terminals.
pub(in crate::router) struct Shells {
    /// The shell every new terminal starts (or runs a command through).
    shell: Vec<String>,
    /// Shells to try when `shell` cannot be started.
    fallback: VecDeque<Vec<String>>,
    emulator: EmulatorSettings,
    /// The installed integration scripts, if any.
    integration_dir: Option<IntegrationDir>,
    /// Integration for launches that do not say.
    integration: bool,
}

impl Shells {
    /// Settings with the integration scripts in `integration_dir` and no
    /// shell: the router [`set`](Self::set)s the rest before any terminal
    /// starts.
    pub(in crate::router) fn new(integration_dir: Option<IntegrationDir>) -> Self {
        Self {
            shell: Vec::new(),
            fallback: VecDeque::new(),
            emulator: EmulatorSettings::default(),
            integration_dir,
            integration: false,
        }
    }

    /// The settings changed: new terminals use these (the integration
    /// scripts stay where they were installed).
    pub(super) fn set(
        &mut self,
        shell: Vec<String>,
        fallback: Vec<Vec<String>>,
        emulator: EmulatorSettings,
        integration: bool,
    ) {
        self.shell = shell;
        self.fallback = fallback.into();
        self.emulator = emulator;
        self.integration = integration;
    }

    /// The integration scripts are in `dir` from now on (`None`: new shells start without them).
    pub(super) fn set_integration_dir(&mut self, dir: Option<IntegrationDir>) {
        self.integration_dir = dir;
    }

    /// A terminal taken over gets its colors when the router knows its profile.
    pub(super) fn adoption_settings(&self) -> EmulatorSettings {
        EmulatorSettings {
            colors: None,
            ..self.emulator
        }
    }

    /// The shell new terminals start.
    pub(super) fn shell(&self) -> &[String] {
        &self.shell
    }

    /// The next fallback shell to try, taken off the list.
    pub(super) fn next_fallback(&mut self) -> Option<Vec<String>> {
        self.fallback.pop_front()
    }

    /// `shell` started where the shell did not: it is the shell until the
    /// next settings change.
    pub(super) fn fell_back_to(&mut self, shell: Vec<String>) {
        self.shell = shell;
    }

    /// A spec running `shell` in `cwd` at the initial size.
    fn base_spec(&self, shell: Vec<String>, cwd: Option<&str>) -> SpawnSpec {
        SpawnSpec {
            shell,
            cwd: cwd.map(str::to_owned),
            cols: INITIAL_SIZE.0,
            rows: INITIAL_SIZE.1,
            emulator: self.emulator,
            ..SpawnSpec::default()
        }
    }

    /// The spec that starts `shell` in `cwd`: the environment `env` (the
    /// profile's, then the terminal's own variables), then the integration
    /// variables (and, with integration on, the argv or environment rewrite
    /// that loads the script), so a profile cannot override them;
    /// `TERM`/`COLORTERM` come last, in the spawner. `integration` is the
    /// launch's choice; `None` takes the setting's. Also says whether the
    /// shell will load the script.
    pub(super) fn shell_spec(
        &self,
        shell: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
        integration: Option<bool>,
        nonce: Option<&str>,
    ) -> (SpawnSpec, Injected) {
        let mut spec = self.base_spec(shell.to_vec(), cwd);
        spec.env = env.to_vec();
        let inject = integration.unwrap_or(self.integration);
        let injected = prepare_shell(
            &mut spec,
            self.integration_dir.as_ref(),
            nonce,
            inject,
            &|k| std::env::var(k).ok(),
        );
        (spec, injected)
    }

    /// The spec that runs `argv` in `cwd` through the shell as a login
    /// shell, with the environment `env` and no integration.
    pub(super) fn command_spec(
        &self,
        argv: &[String],
        cwd: Option<&str>,
        env: Vec<(String, String)>,
    ) -> SpawnSpec {
        let mut spec = self.base_spec(wrap_in_shell(&self.shell, argv), cwd);
        spec.env = env;
        spec
    }
}
