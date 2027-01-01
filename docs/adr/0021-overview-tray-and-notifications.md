# 0021. The Overview, the tray helper and desktop notifications

- Status: Accepted (2026-12-08); superseded in part by 0026 (helper restarts); superseded in part by 0035 (what keeps the server); superseded in part by 0038 (the `Activator`); amended by 0042 (live config); superseded in part by 0043 (a preview never resizes); amended by 0046 (the tray item and the notifications); superseded in part by 0047 (desktop settings); superseded in part by 0048 (activation tokens for new windows; raising on X11); revised 2026-12-08 (#157); revised 2026-12-10 (#232, #233, #236, #305, #353); revised 2026-12-11 (#448); revised 2026-12-13 (#549); revised 2026-12-31 (#798)
- Date: 2026-12-08
- Deciders: owner, Claude session

## Context
Spec §7.6 wants one Overview (inbox and session manager), a tray icon with a "needs you" count, and desktop notifications, all usable with no window open and on desktops with no tray. The windows are one process each (ADR-0014), the server owns every terminal (ADR-0001) and uses threads, not an async runtime (ADR-0011). Plan: `docs/superpowers/plans/2026-12-06-v1-overview-tray-notifications.md`.

## Decision
- **The Overview is an overlay inside the window it is opened from**, not a process or a window of its own. Ctrl+Shift+O, Window → Open Overview and the palette open it; it is reachable without a tray. A pop-out window is not in v1.
- **Protocol 9; connections without a workspace.** `AttachTo::Overview` (a window with no workspace yet) and `AttachTo::Tray` (the helper) are observers: they hold no workspace and never resize a PTY.
  - A window's Overview is a subscription (`SubscribeOverview`); the server builds one `OverviewView` per change, coalesced like any other latest-wins message.
  - **Attaching in place reuses `SwitchWorkspace{to, launch}`** (R5): from an observer it attaches a detached workspace, or a new one with the profile's launch. A workspace shown in another window gets a `Notice`, never a swap. The variant's meaning depends on the connection kind, which its doc says.
  - A workspace-less window attaches whatever the user picks; New Window, New Tab and New Workspace from it attach a new workspace in place (owner fork F1, plan section "Forks"). Choosing a terminal shown elsewhere raises that window and closes the empty one. `QuitAll` from an observer is honoured, because the tray's Close All… with no window open confirms in a workspace-less window (plan, Rulings ledger).
  - An observers-only server with no terminals exits, so neither an empty window nor the tray keeps it alive.
  - Observer messages are explicit in the router; the tray whitelist ignores everything else (input, paste, resize, row actions), and a window's input reaches only terminals it shows or previews.
- **Preview.** A window previews one terminal: it receives that terminal's updates without owning it, and may type into it, never resize, scroll or send mouse. Each terminal has one primary damage consumer; handing it over (a promoted empty window, a tab moved between windows) sends a full update. Previews count as visible for the visibility and shown-elsewhere checks (R9). The UI's preview terminal bypasses the workspace's terminal map (R16), which would prune it. A preview carries a full screen per push; that cost is deferred to the performance wave.
- **Notification ordering.** A `TerminalNotification` sits in the latest-wins slot ahead of the `Overview` that reports the same change, so the helper sees the program's notification before the Needs you it raises and merges them into one. The server forwards at most 10 per terminal per 10 s (ADR-0019 D17) after one guard call that fans out to the holder and to every tray (R6).
- **The tray helper.** A headless process named `witty-tray` (a sibling of `witty-server`; the name is part of the contract) owns the tray icon and every desktop notification, so both work with no window open and no desktop service runs in the server.
  - The server starts it once the first window with a workspace attaches, and starts it again when it disconnects without saying goodbye, at most 3 times per 10 minutes. The helper says goodbye (a `Detach`) when it has neither a notification client nor a tray icon (both disabled, or no session bus), so it is not restarted for nothing.
  - `WITTY_TRAY=0` in the server's environment disables it; tests and private environments use it so they register nothing on the real bus. `[tray] enabled` and `[notifications]` follow the file live (`service/follow.rs`): turning the tray off drops the icon (which unregisters it), turning it on starts one; turning notifications off closes what the helper showed, shows in flight included, and turning them on starts a new client. With neither left, the helper says goodbye.
  - Policy is pure (`witty-tray::policy`, `menu`, `badge`) and takes time as an argument. Status notifications fire on transitions seen after the helper's first view (never at start, and never on switching notifications back on: the policy sees every view while they are off, so what changed meanwhile is not news, and a show decided while no client exists counts as failed); each event is its own notification and they stack. A terminal's notifications are withdrawn **on the looking edge** (not looking to looking), whatever `when` is, and when it ends: level-triggered withdrawal would close notifications the user opened deliberately while looking. `Occasion::Always` notifies even while looking; Unfocused and Invisible use the default looking rule (R23).
  - Notification text is plain: titles and bodies are cleaned of control characters and capped; the summary is never escaped, the body only when the service lists `body-markup` (R20). A program notification and the Needs you it raises give one notification.
  - **Tray menu ids are stable, for every item.** The caller supplies every id, submenus and separators included (`witty-dbus` generates none), and one id never changes kind. Fixed actions, the two fixed submenus and the three separators have reserved ids; a terminal's Reveal id derives from its `TerminalId` and a workspace's submenu id from its `WorkspaceId`, in ranges that cannot meet (`crates/witty-tray/src/menu.rs`, `ids`). A dbusmenu `Event` carries no layout revision: sequential ids would let a stale host menu click run a different action (Hide Permanently writes the config). Hosts keep the properties of an item they already hold, so an id that was a separator and then a submenu would stay drawn as a separator. An unknown id, a submenu's and a separator's are ignored. A terminal or workspace whose id does not fit its range is left to the Overview. The disabled header is a non-action with its own id (R22, amended).
  - **The helper follows the notification server and the bus.** When the notification server's name gets a new owner, the ids of what the old one showed are forgotten (a click carrying one could be the new server's notification of that number), and the new server is assumed to render markup until it answers. A shown notification is tracked only when the server that answered the `Notify` call (the reply's sender, a unique bus name) owns the name as the helper knows it, whatever the timing: an answer from a server whose takeover has not reached the helper yet waits for it (every server answers only after its takeover, and takeovers arrive in order), and an answer from a replaced server is never tracked (nor one from a server that took the name back before the helper heard of it). Every close goes to the unique name of the server that gave the id, never to the well-known name, where it could close another server's notification; so the notifications of servers no longer current (forgotten ids, stale answers) are closed at their own server when notifications are switched off or the helper exits. At exit the helper closes what it showed within one 2 s budget that its last messages to the server share; after a lost bus it closes nothing and sends no `Detach`, so the server restarts it. In `witty-dbus` an `ay` decodes to one byte-array value and counts as one value against `MAX_VALUES`.
  - A service check about 3 s after start tells the user once ever (a state file under `$XDG_STATE_HOME/witty`) what to install; a service the helper does not use is reported as present. A notification service counts as present when it owns its name or is in `ListActivatableNames` (R21). It checks again when the bus says that a tray host or a notification service came or went, never by polling; only the first check can give the hint.
- **Our own D-Bus client (`witty-dbus`)**, no zbus, ksni or notify-rust: owner decision 3 (plan section "Owner decisions"), in the spirit of ADR-0011 (threads only, no runtime) and to keep the tree small and the untrusted-input surface ours to test. It parses the bus address, speaks SASL EXTERNAL, encodes and decodes messages, runs one reader thread, and carries Notifications, StatusNotifierItem and dbusmenu, the settings portal's ReadOne (#353), and the calls that ask systemd for a scope (ADR-0071). The `witty-server` crate and the keeper never link it or `witty-tray`: `cargo tree -p witty-server -e all | grep -c witty-dbus` is 0, and so it is for `witty-keeper-app`. The server program (`apps/server`) links it for one use, asking systemd for scopes, on a thread of its own that a start waits for only up to a time limit (ADR-0071).
  - **The decoder bounds what a peer controls.** `MAX_MESSAGE` is 1 MiB, `MAX_ARRAY` 64 KiB, `MAX_VALUES` `MAX_MESSAGE / 8`, container nesting 64 (the 65th is refused, as in the specification and libdbus), array nesting 32. Lengths are checked against the remaining input before any allocation. An undecodable or oversize frame is skipped when its length allows, and ends the connection when it does not. Tests: `mutated_messages_never_panic`, `hostile_lengths_are_refused`, randomized round trips, and ignored tests against a private `dbus-daemon`.
  - **A signal from a well-known name is accepted only from that name's current owner.** `AddMatch` does not filter unicast signals sent to us, so the client tracks owners (`GetNameOwner`, `NameOwnerChanged`) and compares unique names; with the owner unknown the signal is dropped. Without this a peer could forge `ActionInvoked`.
  - Exported objects accept only state that can be served (a trial encode of `GetAll` and `GetLayout`; pixmaps up to 128 px), cap click batches, and mask and deduplicate requested names and ids.
  - Calls that can block on the bus (up to 5 s) run off the server-connection thread.
- **Wayland activation with input-serial tokens.** winit 0.30 cannot raise another window or send an input serial with its token request, so compositors with focus-stealing prevention ignore its tokens. `witty-platform` (feature `wayland`) adds an `Activator`: its own xdg-activation client on eframe's connection, on a private event queue, tracking the latest input serial on our surface (key press, button press, enter). A window asks it for a token, sends it with `Reveal`, `ShowOverview` or `OpenOverview`, and the server passes it to the target window in `Raise`; that window activates its surface with it, and falls back to a request for attention when there is no token (X11 asks for attention only, until its `Activator` lands before the first public release, #448). A tray click or a notification click goes through the same path with the desktop's token. A window that starts another window (New Window, Move Tab to New Window, a tab dropped outside every window) asks the same `Activator` for the new window's token, and uses the toolkit's only when it has no `Activator`. A window has one token request in flight, so a launch and a reveal never take each other's token; a new request replaces the one in flight, and the replaced request's answer is never delivered. Only New Window on KWin (focus stealing prevention High) has been checked by hand; the other two actions and GNOME are #434.
  - **The API is sound within a stated limit.** It adopts borrowed handles, is `!Send` and `!Sync`, and each call that touches Wayland takes the display again and proceeds only if it is the adopted one; `close(self, &display)` frees the objects and a plain drop leaks them rather than touch the display. The check compares addresses, so it assumes **one Wayland connection per process**: address reuse after a display is freed, and a display and surface from different connections, are not detected.
  - **Feature unification (R24).** `cargo build --workspace` compiles `witty-platform` with the feature for every dependent, `witty-server-app` included, while `cargo tree -p witty-server` has no path to it. The check holds for `cargo install --path apps/server`. `dlopen` is on, so nothing links `libwayland` at build time.
- **Tokens are bounded wherever they travel**: at most 256 bytes of UTF-8 with no whitespace, control or format character (`MAX_ACTIVATION_TOKEN`), validated on every hop (server, tray, window).
- **Mute and Watch** are one server-held `Attention { Normal, Muted, Watched }` per terminal, not persisted. Mute drops notifications and the tray count and keeps the status visible; Watch notifies on every change into a state other than Idle, still quiet while looked at unless `when = "always"`.
- **Seen is deliberate in the Overview.** A previewed terminal is marked seen after a dwell of 1 s on screen in a focused window, or when the user types into it, never on selection alone: under a Done filter the list would otherwise drain itself row by row. A selected row that stops matching the filter stays selected until the selection leaves it.

## Alternatives considered
- **A separate Overview window or process.** Rejected by the owner: a process of memory and a window to manage for what an overlay does.
- **zbus, ksni or notify-rust.** Rejected by the owner: dependency weight and an async runtime (ADR-0011). Wrong if our client's upkeep costs more than the saving.
- **The server owning the tray and notifications.** Rejected: a bus stall would sit beside terminal I/O.
- **A raw-handle `Activator::new` (the plan's signature).** Rejected: safe code could pass dangling handles. Borrowed handles cost every call passing the window.
- **A separate crate for the Wayland code to keep the feature out of the workspace build.** Rejected for its cost: the standards would need a second place for `unsafe`.
- **Level-triggered withdrawal, or marking seen on selection.** Rejected for the reasons above.

## Consequences
- The helper must stay named `witty-tray` and sit beside `witty-server`; the server finds it there.
- The `witty-server` crate and the keeper never link `witty-dbus` or `witty-tray`; a change that adds either to their trees fails the `cargo tree` check in the standards (§1.2).
- Raising a window across processes needs a Wayland compositor with xdg-activation; X11 gets attention only until #448, which the first public release requires.
- With no tray host or notification service, the user is told once and the Overview remains the way in.
- A `[tray] enabled` change applies live.
- Real tray hosts and notification daemons are NOT MEASURED; only fakes and a private `dbus-daemon` ran.
- The helper's memory and binary size, the tray menu push rate, the Overview's rebuild cost and the full-screen preview push are unmeasured (performance wave).
- While a window's Overview is open (the window is subscribed), only the terminal it previews counts as looked at; the window's panes count as hidden until it closes. Clear all (`ClientMsg::MarkAllSeen`) clears Done, Failed and New output in every workspace.

## Revisions

- 2026-12-08 (#157): the Overview's looked-at rule and Clear all are stated. Replaced, in Consequences, the last
  bullet:

  > - An open overlay still counts the panes behind it as looking at them; the fix is tracked (#128).

  Why: #128 was fixed: while a window's Overview is open, only the terminal it previews counts as looked at.
- 2026-12-10 (#232, #233, #236, #305, #353): the tray helper follows the file, the notification server and the bus;
  every tray menu id is the caller's; `witty-dbus` carries the settings portal. Added, in Decision, the tray helper's
  sub-bullet "The helper follows the notification server and the bus" (#233, #236, #305). Replaced, in Decision, the
  tray helper's second sub-bullet:

  > - `WITTY_TRAY=0` in the server's environment disables it; tests and private environments use it so they register nothing on the real bus. `[tray] enabled` is read when the helper starts, so changing it needs a restart; `[notifications]` follows the file live.

  in its third sub-bullet, the sentence:

  > Status notifications fire on transitions seen after the helper's first view (never at start); each event is its own notification and they stack.

  its fifth sub-bullet:

  > - **Tray menu ids are stable.** Fixed actions have reserved ids and a terminal's Reveal id derives from its `TerminalId`, because a dbusmenu `Event` carries no layout revision: sequential ids would let a stale host menu click run a different action (Hide Permanently writes the config). An unknown id is ignored. The disabled header is a non-action with its own id (R22, amended).

  in the `witty-dbus` bullet, the words:

  > and carries Notifications, StatusNotifierItem and dbusmenu.

  and, in Consequences, the bullet:

  > - A `[tray] enabled` change applies at the next helper start.

  Why: the helper follows `config.toml` live (ADR-0042) and switching notifications back on must not replay what
  changed while they were off (#233); a host keeps the properties of an item it already holds, so a generated id
  reused across kinds broke the menu (#232); a notification answered across a notification-server change must be
  tracked by the server that answered it (#305), and the architectural review asked for the exit and `ay` rules
  (#236); windows read the desktop's settings through `witty-dbus` (#353, ADR-0047).
- 2026-12-11 (#448): X11 raising is required before the first public release; the feature is named as built.
  Replaced, in Decision, in the "Wayland activation with input-serial tokens" bullet, the words:

  > `witty-platform` (feature `wayland-activation`)

  and, in Consequences, the bullet:

  > - Raising a window across processes needs a Wayland compositor with xdg-activation; X11 gets attention only.

  Why: the platform seam plan merged the feature into `wayland`, and the owner ruled that X11 only asking for
  attention may not ship in the first public release (#448).
- 2026-12-13 (#549), Decision: "**Tokens are bounded wherever they travel**: at most 256 bytes of printable ASCII (`MAX_ACTIVATION_TOKEN`), validated on every hop (server, tray, window)." Why: winit's X11 startup IDs begin with the host name, so a non-ASCII host name made every X11 token fail the rule. One rule in `witty-core` (`valid_activation_token`) now serves every hop.
- 2026-12-31 (#798): the server program links `witty-dbus` to ask systemd for scopes. Replaced, in Decision, in the
  "The tray helper" bullet, the words:

  > so both work with no window open and the server stays free of D-Bus.

  in the "Our own D-Bus client (`witty-dbus`)" bullet, the words:

  > and carries Notifications, StatusNotifierItem and dbusmenu, and the settings portal's ReadOne (#353). The server never links it or `witty-tray`: `cargo tree -p witty-server -e all | grep -c witty-dbus` is 0 and `cargo tree -p witty-server -i witty-dbus` finds no package.

  in Alternatives considered, in "The server owning the tray and notifications", the sentence:

  > Rejected: it would link D-Bus, and a bus stall would sit beside terminal I/O.

  and, in Consequences, the bullet:

  > - The server never links `witty-dbus` or `witty-tray`; a change that adds either to its tree fails the `cargo tree` check in the plan.

  Why: a memory kill in one terminal ended every terminal, and only systemd can give each a unit of its own. The reason
  for the old rule, a bus stall beside terminal I/O, does not apply to a call on a thread of its own that is waited for with a limit (ADR-0071).
- 2027-01-01 (#875): the service check is made again when a service comes or goes. Added, in Decision, in the tray
  helper's sub-bullet on the service check, its last sentence. Why: a tray turned on while Witty ran left the
  Overview's "No system tray found" line in place until the next login.
