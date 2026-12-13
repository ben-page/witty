# 0047. Windows read the desktop's settings through jetty-dbus

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
An unset `font.family` should use the desktop's monospace font, which the desktop publishes through the XDG settings
portal on the session bus (#353). ADR-0021 kept D-Bus out of the server and put Jetty's own D-Bus client, `jetty-dbus`,
in the tray helper only. The owner decided on 2026-12-10 that windows may use it too; that shipped and was recorded as
an amendment on ADR-0021's status line.

## Decision
This adds to ADR-0021's "Our own D-Bus client (`jetty-dbus`)" a second user, the windows; its rule that the server
never links `jetty-dbus` or `jetty-tray` stands.

- **A window reads the settings portal's `monospace-font-name` once, at window start**, through `jetty-dbus`, on a
  background thread, within 1 s; no answer (no bus, no portal, a late answer) falls back to fontconfig's.
- **The call lives in `jetty-platform`, behind feature `desktop-settings`**, which only `jetty-ui` enables. The
  server stays free of D-Bus: `cargo tree -p jetty-server -e all | grep -c jetty-dbus` prints 0.
- As with feature `wayland` (ADR-0021, "Feature unification"), a `cargo build --workspace` unifies the feature into
  every dependent's `jetty-platform`; `cargo tree -p jetty-server` has no path to it.

## Alternatives considered
- **The server or the tray helper asks the portal and tells the windows.** A wire change, and the server would link
  D-Bus or wait on the helper for a window's font.
- **A D-Bus crate in the windows.** ADR-0021 rejected zbus and its async runtime; `jetty-dbus` already speaks the
  portal's `ReadOne`.
- **fontconfig only.** Its `monospace` match need not be the font the user picked in the desktop's settings (#353).

## Consequences
- Code: `MonospaceQuery` (`crates/jetty-platform/src/desktop.rs`), asked by `MonospaceFamilies::ask`
  (`crates/jetty-platform/src/font.rs`) from `crates/jetty-ui/src/app.rs`; `read_setting`
  (`crates/jetty-dbus/src/settings.rs`); the feature in `crates/jetty-platform/Cargo.toml` and its one user in
  `crates/jetty-ui/Cargo.toml`.
- Tests: `read_one_answers_the_value_inside_its_variant` (`crates/jetty-dbus/src/settings/tests.rs`);
  `no_portal_is_no_answer`, `no_bus_is_no_answer`, `a_silent_portal_is_no_answer_by_the_deadline` and
  `the_connection_is_closed_after_the_read` (`desktop.rs`). They run only with the feature on, as the gate's
  `cargo test --workspace` has it.
- A change to the desktop's font reaches a window at its next start.
- The standards' dependency rule names this exception (`docs/engineering/standards.md`, "`jetty-server` never depends
  on `jetty-dbus`").
