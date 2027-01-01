# 0038. Platform capabilities are cfg-selected modules, and the gate checks Windows and macOS builds

- Status: Accepted (2026-12-11); revised 2026-12-13 (#448); revised 2026-12-13 (#477); revised 2026-12-13 (#475); revised 2026-12-14 (#525); revised 2026-12-15 (#611); revised 2026-12-15 (#656); revised 2026-12-15 (#283); revised 2026-12-16 (#651); revised 2026-12-16 (#173); revised 2026-12-16 (#361, #363); revised 2026-12-31 (#798); revised 2026-12-31 (#805); revised 2026-12-31 (#806); revised 2026-12-31 (#854); revised 2027-01-01 (#574)
- Date: 2026-12-11
- Deciders: owner, Claude session
- Related: ADR-0021

## Context
`witty-platform` is the one crate that makes system calls and holds `unsafe` (standards §1.1). Linux comes first
(ADR-0005); Windows support (#21) is not started. Until now the crate's OS code sat in flat files beside its portable
code, called unconditionally, so `cargo check --target x86_64-pc-windows-gnu` stopped in `witty-platform` with 30
errors (#239). Standards §1.1 said each OS capability sits "behind a trait", but none did: callers used free
functions. The capabilities now live in `src/unix/`, one file each, and the root re-exports them.

## Decision

### Capabilities: a module per target, a trait only where a caller chooses
- **A capability with one implementation per target is a `cfg`-selected module**, chosen at compile time: child
  processes, process facts, the IPC endpoint, private files and locks, replacing a file, paths, time and random
  nonces (`src/unix/*.rs`). The ports that need fakes already sit above them (`witty-pty`'s `Source`, `witty-core`'s
  ports), so a trait here would have no second implementation to check it against. For IPC and private files a trait
  would also let a caller supply an implementation that skips the peer check or the file mode.
- **A capability chosen at run time, or that a caller fakes, is a trait**: `WindowSession`, `TokenSource` and
  `Activator` (`window.rs`, feature `window-session`). Which session a window gets depends on its display
  (`window_session`): Wayland's (feature `wayland`), X11's (feature `x11`), none elsewhere.
  `MountTable` (`mounts.rs`) and its portable `NoMountTable` are the same: a caller fakes the table. So is
  `ProcessScopes` (`src/unix/scope.rs`, Linux), which puts a process in a control group of its own; `SystemdScopes`
  (feature `systemd-scopes`, which `apps/server` and `apps/tray` enable) implements it (ADR-0071).
- **Filesystem calls with a deadline are a portable module** (`probe.rs`: `Prober`, `ProbeGuard`, `ProbeError`,
  `PathKind`). They use std threads and channels and make no OS call: the one OS fact, the mount table, comes through
  the `MountTable` trait, and `NoMountTable` on a target with none. The context host and the windows' file checks share
  them (ADR-0028). The test hooks and helpers are behind feature `testing`, which only dev-dependencies enable.
- **A window session offers two capabilities apart.** A `TokenSource` makes tokens that
  carry the latest input on the window; an `Activator` raises a window with a token another window made. A session
  returns either, both or neither (`WindowSession::tokens`, `activator`); a window with no activator asks the toolkit
  for attention. Wayland's session offers both. The X11 session (`src/x11/`, feature `x11`, on connections of its own
  to `DISPLAY` through x11rb's pure-Rust connection, never the toolkit's) offers an `Activator` only: it sends
  `_NET_ACTIVE_WINDOW` with source indication 1 (application) and the time of the input behind the token, then ends the
  token's startup notification. Both sessions also hold the window's key tap (`WindowSession::keys`, ADR-0033):
  Wayland's reads the keyboard on the session's connection, X11's on a connection of its own that a helper thread
  sets up; the raise's connection is not the tap's.
- **On X11 the toolkit makes the tokens.** eframe and winit already make X11 startup IDs
  whose `_TIME<t>` carries the window's last input time, so `witty-ui`'s `ToolkitTokens` serves as the token source
  where the session has none, and the platform only activates. A token travels between windows as that startup ID
  (`DESKTOP_STARTUP_ID` on a new window's launch). The tray (feature `x11`: `server_time`, `click_token`) makes one
  only for a click it received and only when its display is X11 (`WAYLAND_DISPLAY` unset or empty, `DISPLAY` set),
  from the X server's current time read for that click: when its host gave no token with the click, or gave one with no
  X server time (Plasma's tray host and notification server are Wayland clients and hand out Wayland tokens). A raise
  never sends `_NET_ACTIVE_WINDOW` with `CurrentTime` (time 0): a made-up time defeats the window manager's
  focus-stealing rules, which compare times. A window that claims a tab another window dropped raises the same way:
  it asks its own token source for the token (the pointer entering it is its latest input) and activates with it,
  never with `ViewportCommand::Focus`, which winit sends with `CurrentTime`. A raise the window manager refuses is
  not silent: a window that is not focused 500 ms after its activation asks for attention.
- **Witty's X11 windows write `_NET_WM_USER_TIME` on every key and button press, from a patched winit.** winit
  0.30.13 never wrote it, so xfwm4's focus-stealing prevention let an older activation take the focus while the user
  typed. Witty builds winit from the `ben-page/winit` fork at a pinned rev through the workspace `[patch.crates-io]`,
  and `deny.toml` allows that one git source (`allow-git`). The fix is proposed upstream as rust-windowing/winit#4913
  (issue rust-windowing/winit#4914). The fork also leaves out KDE blur (#727, ADR-0062) and draws
  a title bar that Witty fills in where the compositor draws none (#574, ADR-0073). #564 removes the patch once a winit
  release Witty can use carries the fix, makes blur optional and has something in that title bar's place. Witty does
  not set `_NET_WM_USER_TIME_WINDOW`: EWMH makes it optional, and GTK and Qt use it only to spare the window manager
  the work of watching every window.
- **Deliberate (owner, 2026-12-13, #448):** the focus wait is 500 ms; no platform sends `ViewportCommand::Focus`
  after an activation; the tray's X11 token is read from the X server at the click; the X11 session connects to
  `DISPLAY`, not the window handle's display, since Witty opens no window on another; and the toolkit's one token slot
  stays as it is: an answer seen while more than one request is outstanding is dropped (a 300 ms wait, then attention),
  never handed to the wrong window.
- **PTY plumbing is a feature module** (`src/unix/pty.rs`, feature `pty`, which only `witty-pty` enables). It is Unix
  by nature; the gate's `cargo tree` check keeps `portable-pty` out of the client and the tray.
- **Desktop modules** name the desktop's interfaces and may use `std::os::unix` for what they speak: `open.rs`
  (`Desktop`, `XdgDesktop`: `xdg-open` and `xdg-mime`), `desktop.rs` (the settings portal, Linux, feature
  `desktop-settings`), `wayland/` (the window's session, and the clipboard without a window for `clipboard.rs`, on a
  connection of its own) and `xkb.rs` (feature `wayland`), and `font.rs` (`fc-match`; the portal's answer only
  on Linux).
- **Unix-only capabilities are absent on other targets, never stubbed.** The `mod` and its `pub use` are behind
  `cfg(unix)` (or `target_os = "linux"`), so a missing port is a compile error at the caller, never a weaker guarantee
  at run time.

### The gate checks Windows and macOS builds, narrowly
- `scripts/check.sh` runs `cargo clippy --locked --target x86_64-pc-windows-gnu -- -D warnings` for `witty-platform`
  and the crates that build there: `witty-core`, `witty-protocol`, `witty-vt`, `witty-term`, `witty-dbus` and
  `witty-latency-probe`, with `witty-platform`'s feature `window-session`.
- It runs the same for `aarch64-apple-darwin` on those crates plus the ones whose Unix calls macOS has:
  `witty-config`, `witty-persist`, `witty-preview`, `witty-render` and `witty-tray`. The others need Linux-only
  names (`ProcFs`, `ProcessHandle`, the pty waker's eventfd) and join when #22 supplies them. The dev tool `vt-diff`
  builds there but is not checked: nothing ships it. `witty-latency-probe` is checked on both targets: off Linux it
  builds only its stub, and this keeps the stub and its `cfg`-gated dependency table compiling. Random bytes come from
  `getrandom(2)` on Linux and `/dev/urandom` on other Unix systems.
- `rust-toolchain.toml` lists both targets. Clippy denies warnings for the checked crates only, so their
  dependencies stay cached.
- It proves one thing: no OS code outside `src/unix/` and the desktop modules, in those crates' libraries (for
  `witty-latency-probe`, its stub binary: its library is empty off Linux) with default features and `window-session`,
  and no warning there on either target. It does not check their tests, features `conformance`, `pty`, `wayland`,
  `x11`, `desktop-settings` or `systemd-scopes`, or any other crate, and it proves nothing about running on Windows or
  macOS.
- On Windows the root holds the portable names only: `PlatformError`, `ActivationToken`, `MAX_ACTIVATION_TOKEN`,
  `launch`, `MonospaceFamilies`, the editor plan (`EditorEnv`, `EditorSetting`, `OpenPlan`, `plan_open`), the key
  tap's types (`KeyTap`, `NoKeyTap`, `KeyAction`, `KeyMods`, `KeyRecord`, `KeypadKey`, `RecordedKey`, `HeldKeys`,
  `MAX_HELD_KEYS`, `MAX_KEY_RECORDS`), the mount
  table's (`MountTable`, `NoMountTable`), the `probe` module and, with
  feature `window-session` (checked), `WindowSession`, `TokenSource`, `Activator`, `window_session` and
  `raw_window_handle`.

### What a port must supply
A port (`src/windows/`, `src/macos/`) is a sibling of `src/unix/` that the root re-exports under its own `cfg`. It
supplies the names `src/unix/` supplies, or the callers that use a missing one stay Unix-only:
- Child processes: `Pollable`, `Signal`, `wait_readable`; on Linux also `ProcessHandle`, `Ready`,
  `wait_readable_or_exit`.
- Files: `FileLock`, `LockError`, `ServerLock`, `StateLock`, `create_new_private_file`, `create_private_dir_all`,
  `file_change_time`, `file_identity`, `lock_file`, `lock_server`, `lock_state`, `mode_bits`, `open_read_no_follow`,
  `open_read_nonblocking`, `open_regular`, `owned_by_us`.
- Finding a file in child folders: `ChildFolders`, `child_folders_holding`.
- Replacing a file: `FileMode`, `FileStamp`, `OnSymlink`, `ReplaceError`, `ReplaceOptions`, `remove_stale_temps`,
  `replace_file`.
- IPC: `ConnectError`, `Listener`, `Stream`, `accept`, `connect`, `connect_at`, `connect_trusted_at`, `listen`,
  `listen_at`, `own_euid`, `peer_is_us`, `peer_pid`, `set_read_timeout`, `shutdown_listener`, `shutdown_stream`,
  `shutdown_stream_write`.
- Paths: `APP_ID`, `config_path`, `config_path_from`, `home_dir`, `home_dir_from`, `runtime_dir`, `runtime_dir_in`,
  `socket_path`, `socket_path_in`, `state_dir`, `state_dir_from`.
- The process: `host_name`, `login_shell`, `lower_thread_priority`, `passwd_home`, `redirect_stdout_stderr`.
- `/proc` (Linux only; another target answers the same questions its own way): `MAX_GROUP_MEMBERS`, `ProcFs`,
  `ProcIdentity`, `proc_cwd`, `proc_identity`, `process_name`, `shares_mounts`. A port without `shares_mounts` leaves
  `TerminalIo::cwd_is_canonical` at its default, `false`, and no context request carries a canonical path. Contexts stay
  the same, but a dead mount then costs the context host one deadline per folder, reached through a symlink or not
  (ADR-0028).
  `ProcFs::children` lists a process's child processes; a port that cannot returns none, and an agent behind its
  shell (`claude &`) is then not seen as running (ADR-0019).
  `foreground_command` gives the front program's name and arguments. A port without it leaves
  `TerminalIo::foreground_command` at its default, `None`, and no terminal is named after a host or database (ADR-0072).
- The mount table (Linux only): `MAX_MOUNT_TABLE_BYTES`, `ProcMountTable`, `mount_table` (a port with none returns
  `NoMountTable`; the context host then refuses per path only).
- A control group per program (Linux only): `PLACE_LIMIT`, `ProcessScopes`, `ScopeError`, `ScopeLabel`,
  `spawn_placed`; with feature `systemd-scopes`, `SystemdScopes`. A port without them starts every program beside the
  server, as Linux does where there is no systemd (ADR-0071).
- Random and time: `random_nonce`, `monotonic_ns`, `next_local_midnight`.
- PTY plumbing (feature `pty`): `dup_master_fd`, `set_nonblocking`; on Linux also `Waker`, `Writable`,
  `poll_writable_or_woken`.
- The desktop modules, each its own: an opener in place of `XdgDesktop`, a session in place of `WaylandSession`, the
  desktop's font setting.

The security guarantees (standards §1.5: private folders and files with the owner checked through the open handle,
`peer_is_us`) are part of each name's contract, not of the Unix file. Until files and replacing a file are ported,
`witty-config` (its settings writer uses `lock_file` and `replace_file`) does not compile for Windows, nor do the
other `replace_file` callers: `witty-agents` (`settings_write.rs`), `witty-persist` (`versioned.rs`), `witty-pty`
(`integration.rs`) and `witty-tray` (`hints.rs`, `shown.rs`). Because `witty-config` depends on `witty-platform`, the
library crates that depend on `witty-config` stop compiling for Windows through it too: `witty-render`, `witty-ui` and
`witty-tray` (`cargo tree -i witty-config -e normal`).

## Alternatives considered
- **A trait per capability.** It would thread a `dyn` or a generic through `PtySpawner`, the git runner and every
  store, with no second implementation to check it against, and would make the peer check and the file mode
  replaceable by a caller.
- **Stubs on Windows** (functions that return `Unsupported`). A missing port would compile and fail at run time,
  and a stubbed security check reads as a passed one.
- **No Windows check.** The split holds only until the next `use std::os::unix` in a shared file, and #21 would
  start by untangling it again.
- **Dropping `nix`** (it serves the user database lookup and the C time functions, Unix only). It would need `libc`
  as a direct dependency and a new `unsafe` `getpwuid_r` with its buffer loop: more `unsafe` to audit for one crate
  fewer.
- **`cargo check` with `RUSTFLAGS=-D warnings`.** Changed flags rebuild every dependency for the target; clippy's
  `-D warnings` reaches only the checked crates.
- **An X11 raise stamped with the X server's current time** (or `CurrentTime`), all in `witty-platform`. Rejected
  (owner, #448): a made-up time wins the window manager's comparison, so a raise could take focus while the user types
  in another program. The tray's server time is not such a time: the tray reads it for a click it received.
- **X11 input times read by Witty from the X server** (XInput2 raw events on a second connection). Rejected (owner,
  #448): a second copy of the input stream that winit already reads, and raw events are server-wide, not this
  window's.

## Consequences
- A `use std::os::unix` (or a Unix-only crate) in a shared file of a checked crate fails the gate.
- The gate needs the Windows and macOS targets installed (`rust-toolchain.toml` lists them: two downloads), so it
  fails offline on a fresh machine until then. Each cross check takes about 2 s on a warm cache.
- A cross check does not link and runs no test: Windows and macOS behaviour stays untested until #21 and #22.
- A crate that is not checked can regress for Windows unseen; it joins the check when its port lands.
- Until #564, the fork's in-tree `dpi` 0.1.1 replaces crates.io `dpi` 0.1.2, and Witty builds a core GUI dependency
  from a personal git repository. `Cargo.lock` may move other crates when the patch goes.

## Revisions
- 2027-01-01 (#574): in Decision, the patched winit also draws a title bar, and #564 waits for that too. Replaced:
  "#564 removes the patch once a winit release Witty can use carries the fix and makes blur optional."
- 2026-12-31 (#727): in Decision, the patched winit also leaves out KDE blur, and #564 waits for that too. Replaced:
  "#564 removes the patch once a winit release Witty can use carries it."
- 2026-12-13 (#448): in Decision, a window session offers a token source and an activator apart, X11 has a session,
  and the tray makes X11 tokens. Replaced:
  > - **A capability chosen at run time, or that a caller fakes, is a trait**: `WindowSession` and `Activator`
  >   (`window.rs`, feature `window-session`). Which session a window gets depends on its display. Only Wayland has one
  >   today; an X11 window gets none and its raises only ask for attention. An X11 `WindowSession` with an `Activator`
  >   is required before the first public release (owner decision, 2026-12-11; #448).

  and, in Decision, "The gate checks Windows and macOS builds, narrowly", the Windows root's list:
  > feature `window-session` (checked), `WindowSession`, `Activator`, `window_session` and `raw_window_handle`.

  Why: X11 raises now activate with the input's time instead of only asking for attention, and only Wayland's session
  makes tokens.
  Added, replacing no text: the two X11 alternatives in Alternatives considered (from the design the owner approved
  for #448), and the Deliberate bullet in Decision (the owner's rulings on the design's bounds).
- 2026-12-13 (#477): in Decision, "On X11 the toolkit makes the tokens", a window that claims a dropped tab raises
  with its own token. Replaced:
  > One known exception: a window that claims a dropped tab still sends
  >   `ViewportCommand::Focus`, which winit sends with `CurrentTime`, until #477.

  Why: the claim now raises through the window's token source and `Activator` like every other raise, so no raise
  sends `CurrentTime`.
- 2026-12-13 (#475): Added, replacing no text: the bullet in Decision, under "On X11 the toolkit makes the tokens",
  that records the winit fork, and the last Consequences bullet. Why: without `_NET_WM_USER_TIME` on input, another
  program's older activation could take the focus while the user typed.
- 2026-12-14 (#525): in Decision, "The gate checks Windows and macOS builds, narrowly", the latency probe is checked.
  Replaced:
  > The dev tools
  >   (`witty-latency-probe`, `vt-diff`) build there but are not checked: nothing ships them.

  and the Windows bullet's list, "and the pure crates that build there: `witty-core`, `witty-protocol`, `witty-vt`,
  `witty-term` and `witty-dbus`,".

  Why: the probe's non-Linux stub could rot unseen; the check costs under 0.2 s and catches a Linux-only dependency
  that leaks out of the `cfg` table. "Pure" left the Windows bullet because the crates it lists are not all pure:
  `witty-platform` makes system calls, `witty-dbus` holds a socket and threads, and the probe is a tool binary.
- 2026-12-15 (#611): Added, replacing no text: `MountTable` and `NoMountTable` in the trait bullet and the portable
  names, and the mount table in "What a port must supply" (`mount_table` is Linux only, absent elsewhere). Why: the
  context host's prober refuses every path on a mount whose call is stuck, and needs the mount table through a port.
- 2026-12-15 (#656): in Decision, "The gate checks Windows and macOS builds, narrowly", the Windows root's list gains
  the `probe` module, and the capabilities list gains the bullet on filesystem calls with a deadline. Replaced:

  > table's (`MountTable`, `NoMountTable`) and, with
  >   feature `window-session` (checked),

  Why: the windows' file checks need the prober that the context host uses, and `witty-ui` cannot depend on
  `witty-context`. The module needs no port: it makes no OS call, and the Windows and macOS clippy lines already build
  it.
- 2026-12-15 (#283). Decision changed the files list in "What a port must supply". Its old ending was

  > `open_read_nonblocking`, `open_regular`, `utf8_entry_names`.

  The host can find a transcript in child folders without exposing directory listings to
  monitors. The list also gained `owned_by_us` for file ownership checks.
- 2026-12-16 (#651): in Decision, "What a port must supply", the `/proc` names gain `shares_mounts` and what a port
  without it loses. Replaced:

  > `ProcIdentity`, `proc_cwd`, `proc_identity`, `process_name`.

  Why: the path in `/proc/<pid>/cwd` is written as that process's mounts have it, so it names the same folder here only
  when the two share a mount namespace.
- 2026-12-16 (#173): in Decision, "What a port must supply", the `/proc` bullet gains `ProcFs::children` and what a port
  without it loses. Why: the agent host looks for an agent among a shell's children, so that closing its terminal asks
  first.
- 2026-12-16 (#361, #363): in Decision, the X11 session holds a key tap too, and the key tap's portable names gain
  `RecordedKey`, `HeldKeys` and `MAX_HELD_KEYS`. Replaced, in "A window session offers two capabilities apart":

  > The X11 session (`src/x11/`, feature `x11`, on a connection of its own

  and, in "The gate checks Windows and macOS builds, narrowly", the Windows root's list:

  > tap's types (`KeyTap`, `NoKeyTap`, `KeyAction`, `KeyMods`, `KeyRecord`, `KeypadKey`, `MAX_KEY_RECORDS`), the mount

  Added, replacing no text: the sentence on both sessions' key taps. Why: the X11 session now reads keypad keys and
  the full modifier set on a connection of its own, and a key record names a keypad key or the main twin of one
  (`RecordedKey`). `HeldKeys` and `MAX_HELD_KEYS` (before, `HeldKeypadKeys` and `MAX_HELD_KEYPAD_KEYS`) were in the
  Windows root already, missing from the list.
- 2026-12-31 (#798): Added, replacing no text: `ProcessScopes` in the trait bullet, the control group names in "What a
  port must supply", and feature `systemd-scopes` among those the cross checks leave out. Why: each terminal's program,
  and the server with its keeper, runs in a systemd scope of its own (ADR-0071).
- 2026-12-31 (#805), Decision: "(feature `systemd-scopes`, which only `apps/server` enables)". Why: the tray asks for a
  scope for each window it opens (ADR-0071).
- 2026-12-31 (#806): Added, replacing no text: `foreground_command` and what a port without it loses, in "What a port
  must supply". Why: a terminal is named after the host or database its front program is on (ADR-0072).
- 2026-12-31 (#854): Added, replacing no text: what `wayland/` holds, in Decision. Why: an upgrade needs the clipboard
  while it has no window with the focus (ADR-0055).
