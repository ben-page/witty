# 0033. A key tap on the window's Wayland session, with xkbcommon loaded at run time

- Status: Accepted; superseded in part by 0049 (application keypad mode and keypad `*`); revised 2026-12-10 (#331); revised 2026-12-14 (#364, #365)
- Date: 2026-12-10
- Deciders: owner, Claude session

## Context
Programs that switch the keypad to application mode (DECKPAM), and programs that use the kitty keyboard protocol's
keypad codes, Super, Hyper and Meta bits and lock bits, get none of them from Jetty (issue #331, split from #229).
The engine and the wire already carry everything: `jetty-vt` encodes every `Kp*` key under DECKPAM and the kitty
flags, and every kitty modifier and lock bit; `jetty_protocol::KeyEvent` names every `Kp*` key and carries all eight
bits; `jetty-term` converts them unchanged. The loss is in the client:

- egui-winit 0.38 drops winit's key location and maps the keypad digits to the main-row `Key::Num0`..`Num9`; it
  has no `Key` for `*`, so Keypad `*` arrives as text only.
- egui's `Modifiers` has Shift, Alt and Ctrl on Linux (no Super, Hyper, Meta or locks).
- winit 0.30's `ModifiersState` has no Hyper, Meta or lock state, so even winit's events would not be enough.
- eframe 0.38 hands the app egui's `RawInput` only, never winit's events.

So the full modifier and lock set needs the keyboard's xkb state, whatever the event path. The window already runs
its own Wayland client on eframe's connection for activation (ADR-0021), with a private `wl_keyboard` per seat that
receives the same key events winit does, in the same order.

## Decision
- **A platform port.** `jetty-platform` defines `KeyTap` (`drain` records in arrival order, `mods_now`) and neutral
  types: `KeypadKey` (the 29 keys the wire names `Kp*`), `KeyMods` (kitty's eight bit values), `KeyRecord` (key,
  press or release, an opaque code, the modifiers at the event). `NoKeyTap` is the impl for X11, Windows and macOS
  until each gets its own. `jetty-ui` sees only the trait; no `cfg` in its logic.
- **The Wayland impl extends the window's session.** `Activator` becomes `WaylandSession`: the window's Wayland
  connection with two capabilities, activation (when the compositor offers `xdg_activation_v1`) and the key tap.
  It exists whenever the display is Wayland. Its keyboard listener reads the keymap, follows the modifier events in
  an xkb state, and records each press whose keysym is a keypad keysym, and the release of each recorded press under
  its press's key, while the keyboard focuses the window's surface. The tracker remembers the recorded presses per
  keyboard (`jetty_platform::HeldKeypadKeys`, a pure type in the platform port that an X11 tap can reuse); it forgets
  them when the keyboard leaves the window and when the tap turns off, and keeps them across a usable new keymap.
  Feature `wayland-activation` becomes `wayland`.
- **xkbcommon is loaded at run time through `xkbcommon-dl`.** It is MIT licensed, already in `Cargo.lock` as winit's
  own dependency, and loads libxkbcommon with `dlopen` as winit does, so the build gains no crate and no link-time
  library. The FFI wrapper lives in `jetty-platform`, the one crate allowed `unsafe`. A missing library, an
  oversized keymap (over 1 MiB) or a keymap that does not compile turns the tap off.
- **The keymap is read with positioned reads**, never `read`: the file description can be shared with the
  compositor and other clients.
- **Records are matched, not trusted.** The client matches each keypad record to the egui key press it predicts
  (Keypad 4 with Num Lock predicts `Num4`, without it `ArrowLeft`), skipping records egui never reported. A record
  unmatched by the end of the frame after the one it was drained in is dropped. An unmatched press goes exactly as
  before this ADR. Repeats (synthesized by winit client-side, so they have no record) and releases take the name of
  their press. Keypad `*` is matched to its `Text`, repeats while held, and is released by its release record.
- **Modifier sources.** Shift, Alt and Ctrl come from egui's event. Super, Hyper, Meta, Caps Lock and Num Lock come
  from the keypad record for a keypad press, else from the tap's state at the frame. Hyper is reported only when it
  maps to a real modifier Super does not, and Meta only when it maps to one Alt does not. Mouse reports keep egui's
  three bits.
- **Shortcuts match egui's keys as before**: Keypad Enter fires a binding on Enter; keypad chords are not bindable.
  A digit chord matches by place only when egui's own key is a character key, so a keypad navigation key (End, an
  arrow) fires only its own key's bindings. A press the tap names Keypad Begin fires no binding; it goes to the
  program as `KpBegin`.
- **No wire change, no engine change.** The engine's rule stays: under DECKPAM a keypad key sends `SS3` only while
  Num Lock is off.

## Alternatives considered
- **A patched egui-winit that passes the location and winit's modifiers.** A fork to maintain on every eframe
  release, and it still lacks Hyper, Meta and the locks (winit has none).
- **Records for every key, aligned with egui's presses by scancode.** Exact per-press bits for every key, but the
  match needs a mirror of egui-winit's physical key table (about 120 rows, private in egui-winit, drifting with each
  release) and a direct winit dependency in `jetty-ui`. Rejected for now: the per-frame bits differ only when a
  modifier or lock changes between two presses inside one frame.
- **No xkb: the evdev keypad block for location, real modifiers Mod2 and Mod4 for Num Lock and Super.** Cheaper, but
  wrong on keymaps that move modifiers or keypad keysyms, and it can never report Hyper or Meta.
- **The `xkbcommon` crate.** A safe API, but a new crate in the lock and a link-time dependency on libxkbcommon.
- **A second, independent Wayland session for keys.** Decoupled from activation, at the cost of another registry
  roundtrip at window start and a copy of the adoption code; the owner chose to extend the existing listener.
- **The port in `jetty-core`.** Ports usually live there, but this one is client input plumbing, not domain; it would
  add a `jetty-platform` to `jetty-core` edge and keyboard types to the domain crate.
- **An X11 tap now** (its own x11rb connection, XI2 key events, xkbcommon-x11 state). Deferred to a follow-up issue:
  about the size of the Wayland tap again, testable only under Xvfb or Xwayland.

## Consequences
- On Wayland, DECKPAM works with Num Lock off; kitty-protocol programs get keypad codes, Super, Hyper and Meta
  chords (where the compositor passes them) and the lock bits. X11, Windows and macOS keep the old keys until their
  taps exist.
- Every eframe upgrade re-checks the predicted-key table against egui-winit and winit's keysym mapping; a wrong row
  costs that key its keypad name, never a wrong key.
- A main-row key and its keypad twin pressed within one frame can swap names; each still types once.
- With Num Lock on, Shift cancels Num Lock in xkb's default keypad type, so Ctrl+Shift+keypad digit reports a
  navigation key and fires that key's binding (Ctrl+Shift+Keypad 4 moves the tab left), not a profile. With Num Lock
  off, Ctrl+Shift+keypad digit opens profiles.
- The keymap is compiled on the UI thread at window start and on a layout switch; the cost is not measured yet.
- `WaylandSession` is the one place that touches the window's Wayland objects; the trait seam for both its
  capabilities is #126's.

## Amendment (2026-12-10): application keypad mode and keypad `*`

- **Application keypad mode (DECKPAM).** "DECKPAM works with Num Lock off" (Consequences) holds for the keys whose
  keysym does not depend on Num Lock: the operators, Enter and `*` send their `SS3` codes. With Num Lock off, xkb's
  `KEYPAD` type turns the digit keys into `KP_Left`, `KP_Home`, `KP_Begin` and the rest, which the engine sends as the
  navigation keys (`CSI D`, `CSI H`, `CSI E`). Shift with Num Lock off gives the digit keysyms back, and those send
  their `SS3` codes with the Shift parameter. With Num Lock on, every keypad key types plain text. This is xterm's
  behaviour with its default keyboard type, so the engine is not changed.
- **Keypad `*`'s modifiers.** egui reports keypad `*` as text only, with no modifiers and no release. Its Shift, Alt
  and Ctrl therefore come from its keypad record (or the tap's state at the frame for a repeat or release), not from
  egui; every other key keeps egui's three bits as decided above.

## Revisions

- 2026-12-10 (#331): added the section "Amendment (2026-12-10): application keypad mode and keypad `*`", at the
  owner's request. Why: "DECKPAM works with Num Lock off" (Consequences) does not hold for the digit keys on xkb
  layouts, where Num Lock off turns them into navigation keysyms that the engine sends as navigation keys, as xterm
  does; and egui reports keypad `*` as text with no modifiers, so its modifiers come from its keypad record.

- 2026-12-14 (#364, #365): the Wayland tap records a release by its press, and a digit chord matches by place only
  for a character key; a press named Keypad Begin fires no binding. Why: the tap named a release by the keysym at
  release time, so a modifier change while the key was held changed it (on the default layout Ctrl+Alt+Keypad `*` is
  `XF86ClearGrab`, so no release record was made and the program never saw `*` come up), and it recorded the release
  of a key already held when the keyboard entered the window; a keypad navigation key on a digit's place matched
  that digit's binding. Replaced, in Decision (the Wayland impl): "an xkb state, and records each press and release
  whose keysym is a keypad keysym, while the keyboard focuses the window's surface." In Decision (shortcuts), the
  "Shortcuts match egui's keys as before" line gained the sentences on digits matched by place and on Keypad Begin;
  nothing in it was replaced.
