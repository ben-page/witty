# 0056. A port lives beside the types it names

- Status: Accepted
- Date: 2026-12-13
- Deciders: owner, Claude session
- Related: ADR-0038, ADR-0039, ADR-0053

## Context
A port is a trait, or an injected function type, that an adapter or a composition root implements and a consumer
calls through. Standards §1.1 said ports are traits defined in `jetty-core`, with one named exception: the terminal
ports in `jetty_term::ports` (ADR-0039). The code has many others outside core (#495):

- `jetty-ui`: `SettingsPort` (it names `jetty-config`'s settings schema), `OpenWindow` and `SaveScreenshot` (a
  window launch with its protocol ids and activation token, egui's `ColorImage`), `UpgradePort` and `Connect` (the
  window's own types).
- `jetty-preview`: `FileReader` (preview's file facts). `jetty-platform`: `Desktop`, and ADR-0038's `WindowSession`,
  `TokenSource`, `Activator` and `KeyTap`.
- `jetty-server`: `HelperLauncher`, `TerminalKeeper` (descriptors and the keeper's orphans), `BindOwn` (the platform's
  listeners). `jetty-agents`: `AgentService` (descriptors and `jetty_platform::Listener`).
- `jetty-tray`: `Notifier`, `TrayIcon`, `ConfigWriter`, `HintStore`, `ShownStore`, `ClickToken`, `Starter` and
  `Launcher`, in the tray's own types; the tray does not depend on core directly.

Moving them into `jetty-core` would drag serde, protocol, egui, OS-handle or channel types into the crate that must
stay pure, or force core to duplicate those types. Two ports in `jetty-agents` were misplaced the other way:
`AgentSink` named only `AgentEvent`, which is built only from core types, and `ProcessLookup` named only core's
`ForegroundProcess`, and `AgentHost::start` chose its adapter itself.

## Decision
- **A port that names only `jetty-core` types lives in `jetty-core`.** It names at least one core type; any others
  are std's. Examples: `AgentSink` and `AgentEvent` (`crates/jetty-core/src/ports.rs`, `agent/event.rs`),
  beside `ContextSink`, and `ProcessLookup` (`ports.rs`), whose adapter `jetty_agents::SystemProcesses` `apps/server`
  passes to `AgentHost::start`.
- **Any other port lives in a crate that its consumer and its implementations can both depend on, beside the types it
  names:** the consumer's own crate, or the crate that owns the port's types.
  - The consumer's crate: `SettingsPort`, `OpenWindow`, `SaveScreenshot`, `UpgradePort` and `Connect` in `jetty-ui`;
    the tray's ports in `jetty-tray`; `HelperLauncher`, `TerminalKeeper` and `BindOwn` in `jetty-server`.
  - The types' crate: the terminal ports in `jetty-term` (ADR-0039, the first instance of this rule); an OS
    capability in `jetty-platform` (`Desktop`, and ADR-0038's capability traits); file facts in `jetty-preview`
    (`FileReader`); the agent host as the server sees it in `jetty-agents` (`AgentService`).
- **The constraints that hold:** `jetty-core` stays pure; dependencies point inward with no cycles; a port never forces
  a crate to gain a dependency on an outer one.
- **Implementations may live beside the port, in an adapter crate, or in the `apps/*` or `tools/*` composition root.**
  Only a composition root chooses and composes them (`XdgDesktop` beside `Desktop`, `LocalFiles` beside `FileReader`,
  `SystemProcesses` in `jetty-agents`, `SettingsFilePort` in `apps/client`).
- Standards §1.1 states this rule.

## Alternatives considered
- **"Ports are traits in core", with named exceptions.** The list goes stale with every port added, and each new
  port reopens the question this rule answers.
- **Moving every movable port into core.** Core would gain the UI's upgrade and the preview's file facts as concepts,
  and still could not take the ports that name serde, egui, protocol or OS types.
- **The innermost crate that owns the port's types, strictly.** It would move `SettingsPort` into `jetty-config` and
  `SaveScreenshot` into `jetty-render` (the innermost crate that can name egui) for no gain: neither crate consumes
  or implements them.

## Consequences
- A new port's home follows from its signature and its consumer, without a new exception or ADR.
- A port that names only core types and lives elsewhere is a breach of §1.1 and moves to core, as `AgentSink` and
  `ProcessLookup` did.
- `jetty-core` keeps its no-I/O, no-serde, no-GUI rule; the ports outside it are free to name what they need.
