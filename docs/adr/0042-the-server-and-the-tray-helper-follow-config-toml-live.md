# 0042. The server and the tray helper follow `config.toml` live

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0016 took as given that "the server lives for days and reads `config.toml` once at start", and ADR-0019,
ADR-0025 and ADR-0028 built on it: a change to `[status]`, `[keyboard] kitty_protocol`, `shell`, `scrollback_lines` or
`[shell_integration]` waited for a server restart, which a server that lives for days rarely gets. The client already
reloaded the file live. The owner approved the server following the file too (2026-12-09); the tray helper's own
switches followed (2026-12-10). Both shipped and were recorded as amendments on the status lines of ADR-0016, 0019,
0021, 0025 and 0028.

## Decision
This supersedes, as statements of when the server reads its settings: ADR-0016's Context "The server lives for days and
reads `config.toml` once at start."; ADR-0019's Consequence "The server reads `[status]` once at start; changing it
needs a restart."; ADR-0025's "`[keyboard] kitty_protocol` … is read by the server at start" and "changing it needs a
server restart to reach every terminal"; ADR-0028's Context "the server reads `config.toml` once at start (ADR-0016)".
It is the record of ADR-0021's "`[tray] enabled` and `[notifications]` follow the file live" and of its rule that
switching notifications back on is not news.

- **The server watches `config.toml` and applies it by one path, at start and on every reload.** What it takes is a
  `LiveSettings`: the shell and its fallbacks, scrollback, the kitty switch, shell integration, the `[status]` limits,
  and whether the file wants the tray helper (`[tray] enabled || [notifications] enabled`).
- **`[status]` reaches every terminal at once; the rest applies to terminals started after the change.** A running
  terminal keeps what it started with.
- **A bad key costs only itself.** It keeps its running value and the rest of the reload applies; a file that is not
  TOML changes nothing. Each error is logged.
- **The tray helper watches the file itself for `[tray] enabled` and `[notifications] enabled`.** Turning the tray off
  drops the icon (which unregisters it) and on starts one; turning notifications off closes what the helper showed,
  shows in flight included, and on starts a new notification client. Switching notifications back on shows nothing
  for what changed while they were off. With neither on, the helper says goodbye. The server's side, starting a helper
  again when the file turns one back on, is ADR-0045's.

## Alternatives considered
- **Read the file once at start (ADR-0016).** Rejected: a setting change would wait for a restart that ends every
  terminal, or, with the keeper (ADR-0037), for an upgrade.
- **Apply every setting to running terminals.** Rejected for the emulator settings: the engine takes the kitty switch
  and scrollback at construction (ADR-0025, "A runtime switch for kitty"), and a shell's integration is set at its
  launch.

## Consequences
- The reload path: `jetty_config::watch` in `serve` (`apps/server/src/main.rs`); `forward_reloads` and `live_settings`
  (`apps/server/src/settings.rs`); `Router::apply_live` and `Router::apply_settings`
  (`crates/jetty-server/src/router/live_settings.rs`), which `Router::new` also calls with the settings at start. A
  new `LiveSettings` field does not compile until `apply_settings` names it.
- Tests: `live_settings_maps_every_field` and `a_bad_key_keeps_the_running_value` (`apps/server/src/settings.rs`);
  `the_settings_given_at_start_are_applied_as_a_reload_is` (`crates/jetty-server/src/router/live_settings.rs`);
  `status_thresholds_follow_the_file`, `kitty_off_applies_to_new_terminals_only` and
  `scrollback_and_shell_apply_to_new_terminals` (`crates/jetty-server/tests/live_settings.rs`); `tray_off_drops_the_icon`,
  `tray_on_starts_one_and_pushes_the_current_model`, `switching_notifications_on_shows_nothing_for_changes_made_while_off`
  and `a_show_in_flight_at_switch_off_is_closed_and_the_next_one_stays` (`crates/jetty-tray/src/service/tests/switching.rs`).
- A server whose watcher cannot start logs a warning and runs on the settings it started with.
- Profiles stay resolved by the client (ADR-0016): the server never reads them.
