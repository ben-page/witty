# 0047. Windows read the desktop's settings through witty-dbus

- Status: Accepted; revised 2026-12-22 (#784); revised 2026-12-31 (#798)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
The desktop publishes its monospace font through the XDG settings portal on the session bus (#353).
Witty uses it as a fallback if the bundled Monaspace Neon NF family cannot load (#784).
ADR-0021 kept D-Bus out of the server and put Witty's own D-Bus client, `witty-dbus`,
in the tray helper only. The owner decided on 2026-12-10 that windows may use it too; that shipped and was recorded as
an amendment on ADR-0021's status line.

## Decision
This adds to ADR-0021's "Our own D-Bus client (`witty-dbus`)" a second user, the windows; its rule that the
`witty-server` crate never links `witty-dbus` or `witty-tray` stands.

- **If the bundled family is unavailable, a window reads the portal's `monospace-font-name` once at startup**
  through `witty-dbus` on a background thread. The portal has 1 s to answer before Witty falls back to fontconfig.
- **The call lives in `witty-platform`, behind feature `desktop-settings`**, which only `witty-ui` enables. The
  `witty-server` crate stays free of D-Bus: `cargo tree -p witty-server -e all | grep -c witty-dbus` prints 0. The
  server program reaches `witty-dbus` through another feature, `systemd-scopes`, to ask systemd for scopes (ADR-0071).
- As with feature `wayland` (ADR-0021, "Feature unification"), a `cargo build --workspace` unifies the feature into
  every dependent's `witty-platform`; `cargo tree -p witty-server` has no path to it.

## Alternatives considered
- **The server or the tray helper asks the portal and tells the windows.** A wire change, and the server would wait
  on the portal or on the helper for a window's font.
- **A D-Bus crate in the windows.** ADR-0021 rejected zbus and its async runtime; `witty-dbus` already speaks the
  portal's `ReadOne`.
- **fontconfig only.** Its `monospace` match need not be the font the user picked in the desktop's settings (#353).

## Consequences
- Code: `MonospaceQuery` (`crates/witty-platform/src/desktop.rs`), asked by `MonospaceFamilies::ask`
  (`crates/witty-platform/src/font.rs`) from `crates/witty-ui/src/app/new.rs`; `read_setting`
  (`crates/witty-dbus/src/settings.rs`); the feature in `crates/witty-platform/Cargo.toml` and its one user in
  `crates/witty-ui/Cargo.toml`.
- Tests: `read_one_answers_the_value_inside_its_variant` (`crates/witty-dbus/src/settings/tests.rs`);
  `no_portal_is_no_answer`, `no_bus_is_no_answer`, `a_silent_portal_is_no_answer_by_the_deadline` and
  `the_connection_is_closed_after_the_read` (`desktop.rs`). They run only with the feature on, as the gate's
  `cargo test --workspace` has it.
- An ordinary window opens without waiting for desktop font settings. Clearing the terminal font restores
  Monaspace Neon NF. The UI font is independent and defaults to bundled Inter.
- The standards' dependency rule names this exception (`docs/engineering/standards.md`, "`witty-server` never depends
  on `witty-dbus`").

## Revisions

2026-12-22 (#784) made the desktop lookup a fallback for the bundled terminal font. This replaced the following
text in **Context**, **Decision** and **Consequences**, respectively.

> An unset `font.family` should use the desktop's monospace font, which the desktop publishes through the XDG settings
> portal on the session bus (#353).

> - **A window reads the settings portal's `monospace-font-name` once, at window start**, through `witty-dbus`, on a
>   background thread, within 1 s; no answer (no bus, no portal, a late answer) falls back to fontconfig's.

> - A change to the desktop's font reaches a window at its next start.

2026-12-31 (#798) let the server program link `witty-dbus` to ask systemd for scopes (ADR-0071). This replaced the
following text: in **Decision**, in the first paragraph and in the bullet "The call lives in `witty-platform`", and in
**Alternatives considered**, in the first bullet, respectively.

> its rule that the server never links `witty-dbus` or `witty-tray` stands.

> The server stays free of D-Bus: `cargo tree -p witty-server -e all | grep -c witty-dbus` prints 0.

> A wire change, and the server would link D-Bus or wait on the helper for a window's font.
