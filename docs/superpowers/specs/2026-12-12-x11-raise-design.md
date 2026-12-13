# Raising windows on X11: design

Issue: #448. Related: #434 (the Wayland hand check), #361 (X11 keypad and modifier keys). Status: the approach was
approved by the owner on 2026-12-12; this document awaits their approval.

## Intent

On X11 a Jetty window cannot bring itself or another Jetty window to the front. Every raise falls back to asking for
attention, so the window stays behind with a flashing taskbar entry. The owner requires proper raising on X11 before
the first public release.

The design starts from how X11 decides focus. The window manager, not the application, decides whether a window may
take focus (EWMH, "focus stealing prevention"). It decides by comparing times. A request carries the X server time of
the user input that caused it. The window manager compares that time with the last input time of the window the user
is working in, and grants focus only to the newer one. So the correct timestamp for a raise is the time of the actual
click or key press behind it. X11 already defines how that time travels between processes: a startup-notification ID
whose text ends in `_TIME<t>`, carried in `DESKTOP_STARTUP_ID`. Jetty's job is to carry that true time from where the
input happened to the window being raised. That window then sends `_NET_ACTIVE_WINDOW` with source indication 1
(application) and that time, and the window manager judges.

## Goals

- Reveal, Raise Workspace, a tray click and a notification click bring the target window to the front with keyboard
  focus, on X11.
- New Window, Move Tab to New Window and a tab dropped outside every window open in front with keyboard focus, on X11.
- A raise with no recent user input only asks for attention, as the window manager's focus-stealing rules expect.
- After an activation request, a window that does not get focus asks for attention, so a refused raise is never
  silent.
- An automated test checks the three goals above under two X11 window managers.

## Non-goals

- Setting `_NET_WM_USER_TIME` on Jetty's windows. A window manager could then also protect Jetty from other programs
  stealing focus while the user types in Jetty. That is worth doing, but it is a separate change.
- X11 keypad and modifier keys (#361). The X11 session's key tap is `NoKeyTap` until that issue is done.
- Any change to how raising works on Wayland, apart from the shared raise flow below ("What a raise does after it
  asks").
- Ending the launch feedback (the busy cursor) when a launch fails. The desktop's own timeout ends it.

## Anti-goals

- Making up a timestamp for a window-to-window raise (the X server's "now", or `CurrentTime`). That would always win
  against the window manager's comparison, so a raise could take focus while the user types somewhere else.
- A second, separate copy of the input stream (a second X connection that reads input events) to learn input times.
  winit already reads them. Two sources of the same truth drift apart, and the X server's raw input events are
  server-wide, not this window's.
- Stealing focus when the window manager's rules say no.

## Constraints

- `jetty-platform` is the one crate that makes system calls and holds `unsafe` (standards §1.1). Platform behaviour
  chosen at run time is a trait (ADR-0038). `apps/*` are the composition roots.
- egui drops the X server time of input events. winit keeps them: `XConnection::set_timestamp` records the time of
  every event it reads. `Window::request_activation_token` on X11 makes a startup-notification ID
  `<hostname><pid>_TIME<last event time>` and sends the startup-notification `new:` message. eframe exposes this as
  `Frame::request_activation_token` and `Frame::take_activation_token`, on X11 too (eframe 0.38, winit 0.30.13).
- winit's X11 `generate_activation_token` panics if the window's `_NET_WM_NAME` cannot be read or is not UTF-8. Jetty
  always sets a UTF-8 title. The plan checks that the title is set before the first possible token request.
- `x11rb` 0.13 is already in `Cargo.lock` (winit depends on it). Using it directly adds no new crate to the tree.
- The wire's token rule (1 to 256 bytes of printable, non-space ASCII) admits winit's startup IDs when the hostname is
  ASCII. A token that breaks the rule is dropped, as today, and the raise asks for attention.

## Approaches

1. **winit makes the token; `jetty-platform` activates (chosen).** jetty-ui asks eframe for the token, because only
   winit has the input times. A new `x11` feature in `jetty-platform` reads `_TIME` from a token and sends
   `_NET_ACTIVE_WINDOW`. The window manager makes the decision with the true time. Cost: on X11 the token comes from
   the toolkit and activation comes from the platform crate, so the `Activator` splits in two (below). ADR-0038 is
   amended to say so.
2. **Everything in `jetty-platform`, stamped with the X server's current time.** The seam stays whole, but each raise
   carries a made-up time. Jetty would then decide what counts as recent input, not the window manager. Rejected:
   this is the first anti-goal.
3. **Everything in `jetty-platform`, with input times read from the X server directly** (the XInput2 raw events on a
   second connection). This is correct, but it is the most code, and it is the second anti-goal.

The owner asked for the solution that is correct from first principles, and approved approach 1 on 2026-12-12.

## Design

### The token and activation split (my call)

Today `Activator` has three methods: `request_token`, `poll_token` and `activate`. On Wayland one object does all
three. On X11 the first two belong to the toolkit and the third to the platform. The design splits the trait along
that line:

- `TokenSource`: `request_token` and `poll_token`, with today's contract (one request in flight; a new request
  replaces it; taking a token clears it).
- `Activator`: `activate` only.

`WindowSession` offers each one separately (`tokens()` and `activator()`), each `Option`. The Wayland session offers
both, as today. The X11 session offers `activator()` only. jetty-ui supplies an eframe `TokenSource` where the session
offers none and eframe can make tokens (on X11). `RaiseUi` asks the token source for tokens and the activator to
activate. It no longer assumes one object does both. The claim logic in `raise.rs` (`Claim`, `TokenClaim`) is
unchanged: it already treats the token request as one asynchronous request with no id.

The eframe `TokenSource` lives in jetty-ui because jetty-ui owns eframe. It holds no `Frame`: each call receives the
window, so the trait's `window` argument must reach the `Frame` (the plan decides how, for example by having `RaiseUi`
pass the `Frame`, which implements `HasDisplayHandle`, and by implementing the trait for a type that wraps
`&eframe::Frame` for the call). It touches no X11 object itself.

### The X11 session (`jetty-platform`, feature `x11`)

- `window_session` returns an X11 session for a window whose display handle is Xlib or XCB. It opens its own `x11rb`
  connection to the same display (the toolkit's connection is winit's, and its event queue is winit's).
- `activate(window, token)`: reads the time after the last `_TIME` in the token. With no time, or a time of 0, it
  refuses (`PlatformError`), and the caller asks for attention, as today. Otherwise it sends `_NET_ACTIVE_WINDOW` to
  the root window for this window, with source indication 1, that time, and no currently active window. Then it sends
  the startup-notification `remove: ID=<token>` message, so the launch feedback that belongs to the token ends.
  Sending `remove:` for a token that started no sequence does nothing.
- `pump`: nothing to do (no events are read on its connection).
- `keys`: `NoKeyTap` (#361).
- `close`: drops the connection.
- The feature is enabled by jetty-ui on the same targets as `wayland` (Unix other than macOS).

### A window opened by Jetty

This path exists today and needs no new mechanism. A window with no activator (every X11 window today) asks eframe for
the launch token (`crates/jetty-ui/src/app/windows.rs`, `launch_windows`). On X11 that is winit's startup ID with the
source window's last input time, and winit has sent the `new:` message. `launch::command` puts it in both
`XDG_ACTIVATION_TOKEN` and `DESKTOP_STARTUP_ID`. In the new process, egui-winit 0.38 reads `XDG_ACTIVATION_TOKEN`,
then `DESKTOP_STARTUP_ID`, clears both, and creates the window with the token (`create_winit_window_attributes`). On
X11 winit then sets `_NET_STARTUP_ID` on the window and sends `remove:` before the window is mapped, and the window
manager judges the first map by the startup ID's time.

So the new-window goal on X11 may already be met. Issue #448's statement that new windows only ask for attention was
NOT MEASURED against this path. The automated test checks it first. The plan changes this path only if the test shows
a window manager refusing it. Once the X11 session has a token source, launches use that source, which is the same
winit token.

The single window mode handoff reads only `XDG_ACTIVATION_TOKEN` (`apps/client/src/handoff.rs`), so a handoff on X11
passes no token to the window it hands off to. The plan makes it read `DESKTOP_STARTUP_ID` when the first is unset.

### What a raise does after it asks

`_NET_ACTIVE_WINDOW` gets no reply: the window manager grants or refuses it without telling the sender. Today, after
a successful `activate`, `RaiseUi::raise_now` sends `ViewportCommand::Focus`. On X11 winit carries that out as a
second `_NET_ACTIVE_WINDOW` with `CurrentTime`, the made-up time the first anti-goal forbids, and some window
managers grant it. The design changes the raise flow (my call):

- After a successful `activate`, the window sends no `Focus`.
- It waits up to a bound (the plan picks it; about 500 ms) for the toolkit to report that the window has focus.
- If focus does not come in that time, it asks for attention (`RequestUserAttention`), as a raise with no token does.

This is platform-neutral logic in `RaiseUi`, so it applies on Wayland too. There `Focus` today is winit's own
activation request with a token that has no input serial, which compositors with focus stealing prevention ignore.
Dropping it changes nothing they do, and a refused raise now asks for attention instead of doing nothing.

### The tray and notifications

A tray click or a notification click is user input that the panel or notification server received, not Jetty.

- If the host provides a token (`ProvideXdgActivationToken`, or the notification server's `ActivationToken`), it is
  passed on as today. On X11 such a token is a startup ID with the click's time.
- If the host provides none, the tray makes one at the click, only when its own display is X11 by the same rule the
  windows use to pick a display (no `WAYLAND_DISPLAY`, and a `DISPLAY`). Under a Wayland session with Xwayland the
  tray makes none, as today, so Wayland behaviour is unchanged. Then it reads the X server's current time (a
  zero-length property change on a window of its own, the standard way to read the server time), sends the `new:`
  message, and passes `jetty-tray<pid>_TIME<t>` on. The time is milliseconds after the real click, so it is not made
  up the way approach 2 would make it up: the click is the newest user input when it is read. This needs a small X11
  capability in `jetty-platform` (feature `x11`) that the tray app enables.
- The tray never makes a token for anything that is not a click it received.

### What happens without a token

A `Raise` with no token, a token with no `_TIME`, or a refused activation asks for attention, as today. This is the
"no recent user input" case.

## Testing

### Automated, on a virtual X server

An integration test, in the crate the plan chooses, runs each case on Xvfb under Openbox and under xfwm4. It
injects input with the XTEST extension, drives Jetty through its debug actions or its socket, and reads
`_NET_ACTIVE_WINDOW` from the root window to see which window has focus. Cases:

1. Reveal and Raise Workspace from one window to another, after a click in the source window: the target is active.
2. New Window, Move Tab to New Window, and a tab dropped outside (if a drop can be driven; otherwise the hand check
   covers it): the new window is active.
3. A tray-style raise with a token the test makes from the server's current time: the target is active.
4. After the user types in another program's window, a raise whose token is older than that typing: the target is not
   active, and once the focus wait has passed its urgency hint is set (the request for attention).
5. A `Raise` with no token: not active, urgency hint set.
6. No `_NET_ACTIVE_WINDOW` with time 0 (`CurrentTime`) is ever sent by a Jetty window. The test watches the root
   window's client messages through the window manager's log or a substructure listener.

The test needs `Xvfb`, `openbox`, `xfwm4` and lavapipe (`vulkan-swrast`); the owner installed them on 2026-12-12. When
one is missing it skips and prints which, so a skip is never silent. The gate's `cargo test` runs it where the tools are
installed.

Its setup, measured on 2026-12-12 on the owner's machine (KDE Plasma on Wayland):

- Xvfb on a free display number, never `:0`; nothing appears on screen, and the desktop's Xwayland is untouched.
- Each window manager under `dbus-run-session`, so xfwm4's `xfconf` and anything else it activates stay off the
  user's session bus. Openbox and xfwm4 (`--compositor=off`) both start on Xvfb and set `_NET_SUPPORTING_WM_CHECK`.
- `VK_DRIVER_FILES` pointing at lavapipe's ICD only, so the test never depends on the machine's GPU. Xvfb has no DRI3;
  with lavapipe a released `jetty` drew its window there (`--screenshot`; adapter `llvmpipe`, device type `Cpu`).
- `WAYLAND_DISPLAY` unset, and a sandbox: fresh `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `XDG_CONFIG_HOME`, so the
  test never reaches a live Jetty. The runtime folder needs a short path: the server's socket path must fit
  `sun_path` (108 bytes), and a long one stops the server at start.
- The test stops only the processes it started.

### By hand

- KWin on X11 through Xwayland (`env -u WAYLAND_DISPLAY DISPLAY=:0` for the windows and the tray alike): the same
  cases, once, with a real tray and real notifications.
- #434's checklist is unaffected by this design, apart from the shared raise flow, and can run now.

### The eframe token source keeps the trait's contract (my call)

eframe drops winit's request serial and keeps one token, so by itself it cannot drop the answer to a replaced request.
The eframe `TokenSource` emulates the contract instead of loosening it: it counts the requests in flight and drops
answers until the newest request's answer arrives. winit answers X11 requests in order, on one channel. No conformance
suite for the token contract exists today; the adapter's own tests pin it.

## Left to the plan

- How the eframe `TokenSource` reaches the `Frame` through the trait's `window` argument.
- Where the X11 integration test lives, and how it drives Jetty (debug actions, the socket, or both).
- Whether the tray's X11 capability shares the session's code or is a free function.
- The focus wait's bound, and how `RaiseUi` learns of focus (egui's viewport `focused`, which it already reports as
  `WindowFocused`).
- Removing the token variables needs no new code: egui-winit clears them. Any code that must remove an environment
  variable lives in `jetty-platform` (edition 2024 makes `remove_var` unsafe, and `unsafe_code` is forbidden
  elsewhere).
- The ADR-0038 amendment's wording (`TokenSource` and `Activator`, and the X11 session).
