# Engineering Standards

This document is binding for every session that writes code in this repo. If a rule needs to change, change it here in the same commit as the code that needs the change, and record the reason in an ADR (`docs/adr/`). Never drift from a rule silently.

Sources of truth, in order:
1. The design spec: `docs/superpowers/specs/2026-12-04-agent-terminal-design.md` (what to build).
2. ADRs: `docs/adr/` (why the architecture is the way it is).
3. This document (how code is written and organized).
4. The plans in flight: `docs/superpowers/plans/` (the order things are built in). A landed plan retires into this document, `docs/engineering/`, the ADRs and issues.

---

## 1. Architecture rules

### 1.1 Layering (ports and adapters)

Each line names a crate's direct workspace dependencies (`cargo tree -p <crate> -e normal --depth 1`).

```
composition roots: apps/* (and tools/*)
  apps/server ─► server, pty, term, agents, context, git, hosting, persist, config, protocol, platform, core
  apps/client ─► ui, preview, persist, config, protocol, platform, core
  apps/tray   ─► tray, dbus, config, protocol, platform
  apps/keeper ─► protocol, platform

server side                          client side                           tray side
  server ─► agents, pty, term,         ui      ─► render, preview, config,   tray ─► dbus, config,
            protocol, platform, core              protocol, platform, core         protocol, platform
  pty    ─► term, platform, core       render  ─► config, protocol
  term   ─► vt, protocol, core         preview ─► platform
  agents, context, git, hosting ─► platform, core

shared
  config, persist ─► platform, core    (persist: the server's stores, and the client's state)
  protocol        ─► core
  platform        ─► core, and dbus with its features desktop-settings (only ui enables it) and systemd-scopes
                     (only apps/server and apps/tray enable it)

no workspace dependency
  core   domain model + ports (traits). Pure Rust: no I/O, threads, OS, GUI or serde.
  vt     the VT engine. Pure.
  dbus   our own D-Bus client.
```

- **Dependencies point inward.** A crate under `crates/` depends only on crates below it in the diagram, and on no app or tool. `core`, `vt` and `dbus` depend on no workspace crate. `protocol` depends on `core`. `vt`, `dbus`, `preview`, `render` and `tray` do not depend on `core` directly. Apps depend on what they compose.
- **Keep product behavior in `crates/`.** An app may compose services, handle process startup and shutdown,
  supervise processes (including the keeper's process table), and implement ports (ADR-0064). Decisions about
  workspaces, sessions, the UI and notification policy belong in the crates that own them.
- **`core` is pure.** It holds the workspace/tab/terminal/session model, the status state machine, lifecycle rules and context types. It does no I/O and spawns no threads. Behavior is tested with plain unit tests, with no PTYs or windows.
- **A port lives beside the types it names** (ADR-0056). A port (a trait or injected function type that an adapter or composition root implements) that names at least one `core` type and otherwise only std's lives in `core` (e.g. `AgentAdapter`, `AgentSink`, `ProcessLookup`, `ContextProvider`, `ProgramProvider`, `SessionStore`, `ClientStateStore`). Any other port lives in a crate its consumer and its implementations can both depend on: the consumer's own (`ui`'s `SettingsPort`, the tray's ports) or the one that owns its types (the terminal ports in `witty_term::ports`, ADR-0039; OS capabilities in `platform`, ADR-0038). `core` stays pure, and no port gives a crate a dependency on an outer one. Implementations live beside the port, in an adapter crate, or in the `apps/*` or `tools/*` composition root, which alone chooses and composes them. Time is not a port: core reads no clock and takes the moment as an argument (`now`); the server reads the clock once per loop iteration (ADR-0052). This is how new agents, context providers and (v3) plugins get added without touching existing code.
- **The UI never touches PTYs or git.** It does no file or process I/O on the UI thread; config and client state are client-side files reached through injected ports (ADR-0053). It talks to the server through `protocol` only.
- **OS APIs live only in `platform`:** system calls and kernel interfaces (`libc`, `nix`, `rustix`, `/proc`, signals); `pty` keeps its PTY code, an app's `main` installs its own signal handlers (`signal-hook`), and a tool (`tools/*`) may make its own. A capability with one implementation per target is a `cfg`-selected module; one chosen at run time or needing a fake is a trait (`Activator`, `WindowSession`); PTY plumbing is a feature module (ADR-0038). Other crates may use std's Unix extensions for what std already wraps (`OwnedFd`, `UnixStream`, `UnixListener`, the bytes of OS strings), behind `#[cfg(unix)]` in any crate the gate builds for Windows: `term`'s keeper ports (ADR-0050), and `dbus`'s session-bus client (a protocol client over a std socket, a desktop service over D-Bus included, is socket use, not an OS API). Bound: the crates and binaries the Windows cross-check does not build (`server`, `agents`, `pty`, `apps/*`, `tools/*`) name them ungated until the Windows port (#21) gates them. No `#[cfg(target_os)]` in `core`, `protocol`, `agents` or `ui` logic.

### 1.2 Workspace layout

```
Cargo.toml                 # [workspace], [workspace.dependencies], [workspace.lints]
rust-toolchain.toml        # pinned stable toolchain
deny.toml                  # cargo-deny: licenses, advisories, duplicates
crates/
  core/        # domain model, state machines, ports (traits). No I/O, threads, OS, GUI or serde.
  protocol/    # wire types (client↔server, and the keeper's), versioning, framing, the row encoding, caps on peer-supplied sizes
  config/      # schema half, shared by both sides: settings (TOML), validation, keys, profiles, schemes, catalogue, the pure edit; io half: the file's load, watch and write
  vt/          # witty-vt: the VT engine (parser, grid, modes, replies, input encoding, search). Pure; no Witty crate.
  term/        # adapts witty-vt to Witty: engine policy (identity, replies), event policy (OSC 7, 133/633, 7501, 9/99/777), wire rows; the terminal ports (ADR-0039); shared test helpers (feature testing)
  pty/         # implements the terminal ports on a PTY (portable-pty); shell integration; scripted terminals (feature testing)
  agents/      # AgentAdapter impls: osc7501 generic, claude_code, and the agent host thread
  context/     # ContextProvider impls (git) and the context host thread
  git/         # approved Git operations, CLI supervision, worktree checks and change notifications
  hosting/     # CLI-backed Git hosting adapters (gh, glab) implementing witty-core::hosting::HostingProvider
  dbus/        # our own D-Bus client (SASL, wire format, connection) with Notifications, StatusNotifierItem, dbusmenu, the settings portal and systemd's scopes; its connection layer is unix-only (`#[cfg(unix)]`); no unsafe
  persist/     # the store port impls, as versioned JSON files: recently closed, saved workspace layouts, agent consent, repository approvals, client state
  server/      # server orchestration (lib): event loop, client registry, flow control
  render/      # wgpu terminal grid renderer, glyph atlas, shaping and inline image geometry
  tray/        # the tray helper's decisions and service loop (notification policy, tray menu, badge); depends on dbus; the server never links it
  preview/     # link file checks, bounded media metadata and thumbnails behind FileReader
  ui/          # the client window (egui): tabs, panes, menus, palette, Overview, activity panel; its connection to the server
  platform/    # OS integration by capability: src/unix/ (IPC, files, processes, paths, time; PTY plumbing, feature pty), Wayland session (feature wayland), desktop settings (feature desktop-settings), a systemd scope per program (feature systemd-scopes); checked for Windows and macOS
apps/
  server/      # witty-server: args, the background start (through the keeper on Linux), the upgrade's take-over start and starter (`upgrade.rs`, `daemon::take_over`), log, signals, locks, the keeper link, the agent hook client and the tray helper's launcher; lib.rs composes the services
  client/      # witty: args, the server start, single window mode's handoff, the settings port, the upgrade port and the relaunch, GPU choice and logging; opens the window
  tray/        # witty-tray (the name is part of the server's contract, ADR-0021): the desktop services on the session bus, settings, the launcher, icons, exit codes
  keeper/      # witty-keeper (Linux): starts every server, holds each terminal's PTY master copy, reaps orphans, restarts a crashed server (ADR-0037); its table and role rules are a pure lib
tools/         # dev binaries (benchmarks, latency probe, VT engine comparison); composition roots like apps/*, never shipped
packaging/     # build image, download installer and README, notices config, licence texts vendored for crates that ship none
tests/e2e/     # witty-e2e: end-to-end tests, the real server and witty-ui's connection over a socket, headless
```

`witty-term`'s API is written in wire types (`Pos`, `PosRange`, rows) on purpose: `witty-server`, its main consumer, forwards to the wire; `witty-pty` uses only its wire-free parts (ADR-0020).

`witty-server` never depends on `witty-dbus` or `witty-tray`, nor does `witty-keeper-app` (check: `cargo tree -p <crate> -e all | grep -c witty-dbus` prints 0 for each). `apps/tray` depends on both. Two others reach `witty-dbus`, each only via a feature of `witty-platform`: the windows read the desktop's settings with `desktop-settings`, which only `witty-ui` enables (ADR-0047), and the server program asks systemd for scopes with `systemd-scopes`, which `apps/server` and `apps/tray` enable (ADR-0071).

**Tools** (`tools/*`) sit outside the layering in §1.1: no product crate depends on a tool, and a tool may use any crate. A tool's `src/main.rs` is a composition root with the `apps/*` allowances: `anyhow`, `println!`/`eprintln!` for output, and construction of the concrete adapters. A tool with a library (`src/lib.rs`, e.g. `witty-latency-probe`) keeps its logic and tests there, and that library follows §2 in full (typed errors with `thiserror`, no `println!`, rustdoc, lints). An app's library target may hold composition that a tool also runs, so the tool times what ships: `apps/server/src/lib.rs` composes the server's services for both `witty-server` and `witty-drainbench --services`. A tool whose dependencies the gate must not carry (another project's engine, a git source) sits under `tools/` but in the root `exclude` list, with its own lockfile and a check script run by hand: `tools/vt-reference` and `scripts/check-vt-reference.sh` (ADR-0059).

Crate names use the project prefix `witty-` (for example `witty-core`). The crate directories carry the prefix too: `crates/witty-core`, `crates/witty-server`, and so on (the short names above are the crate roles). The app id is `witty` (ADR-0010).

A new crate needs a reason that its neighbors can't absorb. Prefer a module inside an existing crate.

### 1.3 SOLID, applied to Rust

- **Single responsibility:**
  - One reason to change per module.
  - A file over ~400 lines, or a function over ~60, gets reviewed for a split.
  - A type that both decides *and* does I/O gets split: the decision goes in `core`, the I/O in an adapter.
- **Open/closed:**
  - Variation by agent, provider or platform goes through a trait object or generic, not through `match` arms spread across the codebase.
  - Adding an agent means adding a new `impl AgentAdapter` and registering it at the composition root. Nothing else changes.
  - Naming another program's host or database means adding a new `impl ProgramProvider` in `core` and registering it at the composition root (ADR-0072).
- **Liskov:**
  - Every port trait documents its contract: errors, ordering, blocking behavior, and threads.
  - Every trait with more than one impl has a **shared conformance test suite** (a generic `fn conformance<T: Trait>()`) that each impl runs, such as `witty_core::conformance::program_provider_conformance`.
- **Interface segregation:**
  - Small traits.
  - A consumer depends on the narrowest trait that does its job. For example, the server's router holds a `ContextService` (locate, refresh, forget), not the git provider or its thread.
- **Dependency inversion:**
  - High-level policy (`core`, `server`) depends on traits.
  - Construction happens only in `apps/*` and `tools/*` binaries (composition roots, see §1.2).
  - No global singletons. No `lazy_static` or `OnceLock` holding app state.

### 1.4 Concurrency and the hot path

- The PTY read → parse → damage path and the render path are **hot**:
  - No allocation per cell or per frame in steady state.
  - No locks held across I/O.
  - No blocking calls into agents, context or plugins.
- PTY input is written on its own thread, never on the thread that drains PTY output (deadlock found in the v0 spike).
- Cross-thread communication uses channels (`crossbeam-channel`), not shared mutable state. Where shared state is unavoidable, keep it behind one owner type with a narrow API.
- Agent, context and plugin work runs off the hot path. It reaches the server event loop as messages, and has time limits.
- The router thread never takes a terminal's lock, and a terminal's output cannot grow the router's inbox. The router encodes input from the modes each release of the lock publishes (`SharedTerm::input_modes`), and hands scrolls, resizes and queries of terminal text (a selection, span or search) to the asking window's session thread. That takes the lock once for a scroll or resize, and once per step of a query, each step a bounded number of rows (a line span reads its whole logical line, however long). A terminal's events reach the router through one bounded pending slot per terminal. So a flooding terminal, a resize of a long history or a deep search delays no other window, except that as an upgrade begins the router waits for every reader's batch, which waits for whoever holds that terminal's lock (ADR-0060).
- The PTY reader's only agent-related work is one relaxed atomic increment per batch (the output-activity counter).
- No async runtime: the server uses threads and channels. ADR-0060 lists its threads, which of them may take a terminal's lock, and the orders a user can rely on. [ADR-0063](../adr/0063-git-tabs-and-interactive-repository-reads.md) covers Git read and write workers, file notifications and prompt handling.

### 1.5 Security of the local server
- The server can type into every shell the user owns, so its IPC endpoint counts as a credential.
- Unix sockets go in a per-user directory under `$XDG_RUNTIME_DIR`, which must be absolute, a directory, owned by the user and without group or other permission bits (else `PlatformError::UnsafeRuntimeDir`); Witty's own folder in it is 0700 and never a symlink. Windows named pipes get an ACL restricted to the current user.
- **Every** accepted connection checks the peer's user ID (`SO_PEERCRED` / pipe client token) and is rejected unless it matches the server's own.
- Clients verify the **server's** peer user ID too, so a squatted socket name can't capture keystrokes.
- Every size or length from the peer (frame length, grid dimensions) is capped before it's used for an allocation. A wire field that holds text or a list is a capped type (`WireName`, `WireText`, `WirePath`, `WireVec`, …; `crates/witty-protocol/src/capped.rs`), which cannot hold more than its cap and whose decoding refuses more before it allocates past it, except a `TermUpdate`'s rows (`changed`), its `row_starts` and each row's run text and zero-width marks (`EncodedRow`), which are bounded instead by the update's `rows` (`validate_server_msg`), by its columns when the client decodes a row, and by the frame cap (`crates/witty-protocol/src/caps.rs`). Display text the server builds is cut on a character boundary; a path over its cap is absent, never cut; a payload a client sends is refused, never cut. Frame caps go by direction (handshake, client to server, server to client).
- Handshakes run off the accept loop and have a timeout, so a silent or slow client can never block other clients.
- Never log terminal input or output content at levels above `trace`.

## 2. Rust practices

- **Edition 2024.** The toolchain is pinned in `rust-toolchain.toml`, and `rust-version` is set in the workspace.
- **Errors:**
  - Library crates define typed errors with `thiserror` (one `Error` enum per crate, or per module if large).
  - `anyhow` is allowed **only** in `apps/*`, `tools/*` and tests.
  - Errors carry context (which terminal, which path).
  - Never `Box<dyn Error>` in public library APIs.
- **Panics:**
  - No `unwrap()` or `expect()` in non-test code, except for true invariants. Those use `expect("why this cannot fail")`.
  - No `panic!` for recoverable conditions.
  - A panic in one terminal must not take down the server. Isolate per-terminal work and log it.
- **`unsafe`:** the workspace lint forbids `unsafe_code`. `witty-platform` is the one exception: its crate-local lints deny it, and each item that needs it carries `#[allow(unsafe_code)]`. Every `unsafe` block has a `// SAFETY:` comment.
- **Types:**
  - Newtypes for IDs (`TerminalId`, `TabId`, `WorkspaceId`, `WindowId`, `AgentSessionId`), never bare `u64` or `String`. Time has types too: a moment is `UnixSeconds`, a time since server start is a `Duration`.
  - Enums over booleans for states.
  - `#[non_exhaustive]` on public enums and structs in `config`; `protocol`'s types carry none, because both peers are built from this workspace and another version is refused at the handshake.
  - A match over a wire enum names every variant: `clippy::wildcard_enum_match_arm` is denied in `witty-protocol`, in `witty-term/src/wire.rs` and in each module that dispatches a received message (on the server, the tray and the window), so a new variant fails to compile where it is not handled. A function that picks out only some variants may allow the lint, with a comment naming the exhaustive match that guards it.
  - Make invalid states unrepresentable where cheap.
- **Visibility:** default to private, `pub(crate)` next, and `pub` only for the crate's API. Each crate's `lib.rs` is a short, curated list of re-exports.
- **Logging:** `tracing` everywhere, using spans per terminal and per client. No `println!` or `eprintln!` outside `apps/*` argument handling and tool binaries (`tools/*/src/main.rs`, which print their results).
- **Serde:** only in `protocol`, `config`, `persist`, `witty-agents` and `witty-hosting`, which parse external tool JSON formats, in `apps/server` for its MCP server, whose protocol is JSON lines (ADR-0022), and in `tools/*`, which never ship (for example `vt-diff` loading its TOML corpus). `core` types are converted at the boundary, so wire and file formats can evolve without rippling into the domain. Core and wire values convert in one module, `witty_protocol::convert`, and wire and engine values in `witty-term/src/wire.rs`; `witty-server` only assembles views from the model and calls them.
- **Store files** carry a `version`. A change to a store's format bumps it and adds one migrate step from the version before; a store never writes over a file from a newer version: it refuses (`StoreError::Newer`), or saves beside it where the format says so (`JsonFormat::SAVES_BESIDE`). Nor does it write over a file that its last load could not use and could not move aside: the save gives that one another name first (`<name>.unread-<secs>`), or fails. One server holds a state folder at a time (`state.lock`).
- **License:** `MIT OR Apache-2.0` (ADR-0008). Set `license.workspace = true` in every crate. Copyleft dependencies are forbidden, and `deny.toml` holds the allowlist.
- **Dependencies:**
  - Declare them in `[workspace.dependencies]`; crates use `dep.workspace = true`.
  - Every new dependency is justified in its commit message, covering why, its size, and its maintenance status.
  - Prefer small, maintained crates.
  - `cargo deny check` must pass.
  - Don't use `bincode` 3.x.
- **Formatting and lints:**
  - `cargo fmt` with the default config.
  - `[workspace.lints]` enables `clippy::pedantic` as warn, with a short, commented allow list. Also `clippy::unwrap_used`, `clippy::expect_used` (allowed in tests) and `missing_docs` on library crates.
  - `cargo clippy --workspace --all-targets -- -D warnings` passes. The gate, `scripts/check.sh`, holds it and the other checks; `scripts/land.sh` runs the gate before it lands a branch, except a docs-only one. The pre-commit hook checks only that the commit is not on `main` and uses the public identity.

## 3. Testing

- **TDD:** write the failing test first.
- **Unit tests** go in-module (`#[cfg(test)] mod tests`). `core` should reach high coverage with unit tests alone.
  - When the tests outweigh the code, move them to a child file: `#[cfg(test)] mod tests;` loading `<module>/tests.rs` (for a `mod.rs` module, a sibling `tests.rs`). They keep private access through `use super::*`.
  - Splitting a file too large to work in means splitting the code by responsibility first; moving its tests out alone doesn't count as the split.
- **Integration tests** go in each crate's `tests/`. End-to-end tests (a real server plus a headless client over a real socket) go in the root `tests/` (the `witty-e2e` crate, `tests/e2e`).
- **Conformance suites** cover every multi-impl trait (§1.3).
- **Snapshot tests** (`insta`) cover text-level screen state and Overview/tree models. Never pixel snapshots in the gate.
- **Benchmarks** (`criterion`) cover hot paths: parse, damage→update, grid apply, a window's frame (headless) and instance building (`witty-vt` `state_vt`, `history`, `search`, `scroll`; `witty-term` `pipeline`; `witty-ui` `grid_apply`, `frame`; `witty-render` `prepare`, `build_row`, `atlas`; `vt-diff` `feed`). A regression of more than 10% on a hot-path bench needs a written justification in the commit.
- **Allocations are counted with `witty_platform::conformance::allocations`**, which counts what one closure allocates on its own thread; the test binary installs `CountingAllocator`. A test compares two frames or asks for zero, never egui's own total, and takes the least of a few settled frames (`witty-ui`'s `test_frame::settled_costs`).
- **Quiet-machine gates:** the windowed gates (throughput, idle and memory, latency) run through `scripts/release-gate.sh`: in a performance plan's closing session, before it lands (§6), and before every release ([releasing](../rules/process/releasing.md)). They need a graphical Wayland session, so they aren't in the gate (ADR-0013).
  - The latency gate runs with `LATENCY_TARGET=witty`; that preset runs the release server and client in a private XDG environment, so it never touches a running Witty. The default of `perf-latency.sh` stays `spike` (ADR-0013 names it).
  - `REFRESH_HZ` is the monitor's refresh rate (one frame is the threshold); `release-gate.sh` requires it, and the probe warns if it differs from the capture's negotiated rate.
  - `scripts/perf-overnight.sh` runs `release-gate.sh` plus a performance plan's headless baselines, engine gate and profiles in one unattended run (owner-started, like the release gate).
- **Ignored tests:** the GPU (`witty-render`, and `witty-ui`'s `app/gpu_tests.rs`), real-daemon D-Bus (`witty-dbus`), X11 (`witty-platform`'s Xvfb tests of the key tap: Xvfb, `setxkbmap`, `xkbcomp`; `apps/client/tests/x11_raise.rs` and `x11_keys.rs`: Xvfb, openbox, xfwm4, `dbus-run-session`, lavapipe) and Wayland raise (`apps/client/tests/wayland_raise.rs`: headless mutter, `dbus-run-session`, lavapipe) tests are `#[ignore]`d, so the gate skips them. The owner runs `scripts/check-ignored.sh` before a release and in any plan that touches the wgpu path, `witty-dbus`, the window raise or the key taps; it fails when a set fails or runs no tests.
  - The default run also includes the system font tests. Install JetBrains Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC and Noto Sans CJK JP before a release. Run `scripts/check-ignored.sh fonts` after changing system font discovery, shaping or fallback.
  - Request the following sets explicitly.
    - Run `scripts/check-ignored.sh systemd` after changing how terminals, the server, the keeper or the tray's windows are placed in systemd units. It runs `apps/server/tests/memory_kill.rs`, which needs a systemd user manager and cgroup v2. Its memory kill test also needs the memory controller and systemd 259, the first to count the memory kills of a unit. Its tray test also needs `dbus-daemon` and `busctl`. Each test starts units of its own and changes only those and the scopes its own processes run in.
    - Run `scripts/check-ignored.sh pty` when investigating stalled pastes under heavy output. It needs a Linux PTY, `sh`, `stty` and `yes`. The 20-second trace reports the longest gap between damage signals for inspection.
    - Run `scripts/check-ignored.sh latency` by hand after changing the latency probe's capture, input or spike comparison. Use a quiet Wayland desktop with PipeWire, a screen sharing portal, writable `/dev/uinput` and Alacritty (bench setup or `PATH`). Set `REFRESH_HZ` if capture cannot negotiate a rate. Approve screen sharing when prompted. Scroll or drag a window only when the capture check prints `NOW`. Then leave the keyboard and mouse alone while the probe types into real windows. This checks the spike against Alacritty. The release gate still measures Witty.
- **A test that lacks what it needs never prints and returns:** it fails, naming what is missing. It is `#[ignore = "needs X"]` only where the gate cannot be expected to have X (a GPU, a font not in `crates/witty-render/testdata/fonts/`), and then fails when run with `--ignored` without X.
- Tests are deterministic: no sleeps for synchronization (use channels and timeouts), and time comes in as an argument (`now`), so a test chooses it (ADR-0052).
- **Server tests run on scripted terminals; a real shell only proves a property of a real PTY, shell or process.** `ServerConfig::for_tests()` and `witty_pty::testing` give terminals that run no program and take scripted output through the production feed path. A test keeps a real shell only if it asserts the tty line discipline, a real program's bytes, a signal or exit status, `/proc`, or the shell integration scripts. A test waits for the server with a `Sync` barrier or on state, never on a quiet window: absence is shown by syncing the sender, then the observer, then asserting, and a timer that must not fire is a unit test with a chosen `now`.

## 4. Documentation

- Follow the [Git tab guidelines](git-tabs.md) for repository views and their tests. [ADR 0063](../adr/0063-git-tabs-and-interactive-repository-reads.md) covers ownership, trust and command execution.
- Every public item in library crates has rustdoc (`missing_docs` enforced; the gate builds the docs with warnings denied, so a broken or private-item link fails it). Every crate's `lib.rs` opens with a module doc that explains its role and what it must not depend on.
- **ADRs** live in `docs/adr/NNNN-kebab-title.md`, using the template in `docs/adr/0000-template.md`.
  - Write one for any decision that's expensive to reverse, or that a future session might reasonably second-guess.
  - A changed decision revises its ADR in place, quoting the replaced text in a `## Revisions` section; an obsolete ADR keeps its body and changes only its status (`docs/rules/process/docs-and-rules.md`).
- Specs and plans live under `docs/superpowers/` while their work is in flight. When code deliberately deviates from a plan, record it in the plan's ledger of rulings (`docs/rules/process/specs-and-plans.md`, "Executing"). Code and live docs never cite a plan's ids (`D12`, `R22`, `Task 9`): they state the rule or an ADR number (`docs/rules/process/specs-and-plans.md`, "Retiring").
- **Settings catalogue.** A new single-value setting is one entry in `witty_config::entries` (`catalogue.rs`) and one row in `docs/user/settings.md`'s table for its section; a string list (`font.fallbacks`, `shell`) or a set of flags (`menus.chord_modifiers`) is one too. A table (`[keys]`, `[[profiles]]`) has no entry but is documented in the guide.
  - The Settings dialog renders from the catalogue: no hand-written page or per-key widget code, except the pages of the two tables: `[keys]` is edited on the Shortcuts page, drawn by hand from `Action::ALL` and the menus, and `[[profiles]]` on the hand-drawn Profiles page, saved through one `SettingValue::Profiles` edit, which `witty-config` writes in place or as new tables; its checks are `profile_problems`, the loader's own rules. One key has a rule of its own: `menus.chord_modifiers` asks before clearing the shortcuts it would make menu chords, through the clash query (`menu_chord_holders`).
  - While `[keys]`, `[[profiles]]` or `[menus]` has an error in the file, the Shortcuts and Profiles pages and the Menu shortcut keys and Default profile rows are read-only, and a reload that brings such an error undoes their unsaved edits, each row saying why (`LockedBy`, `crates/witty-ui/src/settings_dialog/locked.rs`). Why: the writer reads a broken table as its defaults and checks `[[profiles]]` against `[keys]` and `[menus]`, so an edit there could fail to save, or replace the user's broken hand-written table with old values.
  - The dialog's draft never holds a clash, so a Save never fails on one the dialog let through: a chord another action or profile holds asks first, and Replace takes it from its holder in the same draft change; a reload undoes a kept edit the new file makes clash or refuse, each row saying why. A Save writes only the changed keys and keeps every other byte of `config.toml`, comments included; only a rewrite of the `[[profiles]]` list (an add, delete, duplicate or move) loses the comments inside its tables, and a profile's emptied `env` takes its `[profiles.env]` header and comments with it.
  - The catalogue tests read each entry's default, range and table from the guide's tables (`include_str!`), so the guide and the loader cannot drift. Keep those tables' shape (`| \`key\` | default | range |` under a `` ## `[table]` `` heading).
  - Rejected: generating the catalogue from a schema (`schemars`): a new dependency that still needs every label written and fights the loader's cross-field checks.

## 5. Git and workflow

- `main` is always green, and takes commits only through `scripts/land.sh`. Worktrees, branches and landing: [branches and worktrees](../rules/process/branches-and-worktrees.md), [landing](../rules/process/landing.md).
- Commits are small and focused, using Conventional Commits (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`, `chore:`, `perf:`). Scope is the crate name, e.g. `feat(witty-agents): parse OSC 7501 state`.
- Never commit secrets, local settings or `target/`.

## 6. Performance discipline

- The windowed gates of the product spec §6 (`scripts/release-gate.sh`) are requirements, not aspirations. They are met by **dedicated performance plans**, which run the hot-path benches and the windowed gates and close the gaps they find. A performance plan keeps or reverts a change by two questions (ADR-0040):
  - **Is the gain real?** `scripts/bench-ab.sh` (interleaved rounds, at least 5) prints a verdict per case: "faster" when B's max is below A's min, "slower" when B's min is above A's max, of any size, else "no measurable change". A verdict needs a noise floor: first run `scripts/bench-ab.sh HEAD` (identical binaries) with the same `BENCH`, `CASES` and `ROUNDS` and record the load average; if that A/A run reads "slower" or "faster", the machine is too noisy for a verdict. Criterion's own comparison against a saved baseline is not evidence.
  - **Is it worth its change?** A change with no cost (no new `unsafe`, dependency or wider API, and no harder to read) is kept on any real gain on its target. A change with a cost needs a real gain of at least 10% on its target end to end, or the owner's ruling. Either way no case reads "slower". The commit or its review names which kind it is.
  - A change with no measurable gain may land when it is simpler, without claiming speed.
- **Feature plans** run the normal gate (`scripts/check.sh`) only: no benches, latency runs or windowed gates. They still follow the design rules, which are cheap now and expensive to retrofit: nothing blocks a PTY read loop or the render loop, no per-cell or per-frame allocation on hot paths, slow work (I/O, subprocesses, parsing large files) off those loops. A cost a feature plan suspects but doesn't measure becomes a `perf` issue for the next performance plan.
- **Who measures what.** A session runs what opens no window: `cargo bench`, `witty-drainbench`, `scripts/bench-headless.sh`, `scripts/bench-ab.sh`, `scripts/profile-headless.sh` and `vt-diff`. Only the owner starts what opens windows on the desktop (`bench-slice.sh`, `bench-idle-mem.sh`, `perf-latency.sh`, `profile-windowed.sh`, `release-gate.sh`). No session changes the governor, stops other work or sets `ALLOW_NOISY` to get a verdict: a run on a machine that isn't quiet is NOT MEASURED, and NOT MEASURED is not a verdict.
- Measure before optimizing. Profile with `perf` or `cargo flamegraph`, and record results in the commit or the plan.
  - **Profiles:** `scripts/profile-headless.sh` and `scripts/profile-windowed.sh`. At `kernel.perf_event_paranoid` 2 only flat user-space profiles work; `CALLGRAPH=1` needs 1 or lower, which the owner sets and restores.
  - **Idle, headless:** `witty-drainbench --idle SECS --terminals N --services --cwd DIR` measures per-thread CPU of an idle server composed with the real git context and agent hosts, so a session can A/B an idle fix without a window; `--help` says what it cannot see.
  - **Latency, by stage:** `WITTY_LATENCY_TRACE=1` on the server and the client logs stamps on target `witty_latency` (off, it costs a flag check per event). The latency probe's `witty` preset turns it on and keeps the logs in `target/gate/latency-trace/`, and `scripts/latency-split.sh --probe` joins each probe sample to its stamps: a per-key waterfall of seven hops that sum to the measured latency (the script's header names them).

## 7. Spike exemption

`spike/` (v0) is throwaway, and is exempt from §1 (layout and layering), §4 (docs) and the lint strictness in §2. It still uses `cargo fmt`, typed errors where cheap, and no `unwrap` on I/O paths. Nothing is copied from `spike/` into `crates/` without being rewritten to these standards.
