# 0033. A key tap on the window's session: Wayland's with xkbcommon loaded at run time, X11's with XKB's own tables

- Status: Accepted; superseded in part by 0049 (application keypad mode and keypad `*`); revised 2026-12-10 (#331); revised 2026-12-14 (#364, #365); revised 2026-12-16 (#361, #362, #363); revised 2026-12-31 (#863)
- Date: 2026-12-10
- Deciders: owner, Claude session

## Context
Programs that switch the keypad to application mode (DECKPAM), and programs that use the kitty keyboard protocol's
keypad codes, Super, Hyper and Meta bits and lock bits, get none of them from Witty (issue #331, split from #229).
The engine and the wire already carry everything: `witty-vt` encodes every `Kp*` key under DECKPAM and the kitty
flags, and every kitty modifier and lock bit; `witty_protocol::KeyEvent` names every `Kp*` key and carries all eight
bits; `witty-term` converts them unchanged. The loss is in the client:

- egui-winit 0.38 drops winit's key location and maps the keypad digits to the main-row `Key::Num0`..`Num9`; it
  has no `Key` for `*`, so Keypad `*` arrives as text only.
- egui's `Modifiers` has Shift, Alt and Ctrl on Linux (no Super, Hyper, Meta or locks).
- winit 0.30's `ModifiersState` has no Hyper, Meta or lock state, so even winit's events would not be enough.
- eframe 0.38 hands the app egui's `RawInput` only, never winit's events.

So the full modifier and lock set needs the keyboard's xkb state, whatever the event path. The window already runs
its own Wayland client on eframe's connection for activation (ADR-0021), with a private `wl_keyboard` per seat that
receives the same key events winit does, in the same order. On X11 the window has a session of its own too, on
x11rb connections of its own for raising (ADR-0038), and every client may select a window's core key events.

A main key and its keypad twin (the `5` on the number row and Keypad 5) look the same in egui, and egui 0.38 sets
every press's `repeat` flag to whether its key was already down (`input_state/mod.rs:409-414`): with one twin held,
the other's press arrives as a repeat, and after one twin's release the other's next autorepeat arrives as a press.
egui's events alone cannot tell two held twins apart (#363).

## Decision
- **A platform port.** `witty-platform` defines `KeyTap` (`drain` records in arrival order, `mods_now`) and neutral
  types: `KeypadKey` (the 29 keys the wire names `Kp*`), `RecordedKey` (a keypad key, or the main twin of one),
  `KeyMods` (kitty's eight bit values), `KeyRecord` (the recorded key, press or release, an opaque code, the
  modifiers at the event). `NoKeyTap` is the impl for Windows and macOS until each gets its own. `witty-ui` sees only
  the trait; no `cfg` in its logic.
- **What a tap records, on every platform.** A press whose keysym is a keypad keysym, named by it; else a press of a
  main key that stands where a keypad key's twin is on a US keyboard, by its place (its evdev code), named as that
  twin: the digit row, `-`, `=`, `,`, `.`, `/`, Enter, the arrows and Insert to Page Down. Keypad `+`, `*` and Begin
  have no main twin. A press of a code already held is an autorepeat and makes no record, so every press record is a
  new press. A release is recorded only for a recorded press, under the name its press had (`HeldKeys`, a pure type
  in the port, one per keyboard: it forgets the held keys when the keyboard leaves the window and when the tap turns
  off). Each record carries the modifiers of its own event. A keypad record is logged at `trace` only, and a main
  twin's record never is: it can be a digit of a password. The one rule is `keys/record.rs`; both taps call it.
- **The Wayland impl extends the window's session.** `Activator` becomes `WaylandSession`: the window's Wayland
  connection with two capabilities, activation (when the compositor offers `xdg_activation_v1`) and the key tap.
  It exists whenever the display is Wayland. Its keyboard listener reads the keymap, follows the modifier events in
  an xkb state, and records key events by the rule above while the keyboard focuses the window's surface, with one
  `HeldKeys` per seat, kept across a usable new keymap. Feature `wayland-activation` becomes `wayland`.
- **xkbcommon is loaded at run time through `xkbcommon-dl`.** It is MIT licensed, already in `Cargo.lock` as winit's
  own dependency, and loads libxkbcommon with `dlopen` as winit does, so the build gains no crate and no link-time
  library. The FFI wrapper lives in `witty-platform`, the one crate allowed `unsafe`. A missing library, an
  oversized keymap (over 1 MiB) or a keymap that does not compile turns the tap off.
- **The keymap is read with positioned reads**, never `read`: the file description can be shared with the
  compositor and other clients.
- **The X11 impl is part of the window's X11 session** (`X11Session`, feature `x11`; the tap is `x11/keys.rs`).
  - **Its own connection**, x11rb's pure-Rust one: not the toolkit's, and not the raise's. The raise drops its
    connection when a hung server makes it miss its deadline; once set up, the tap's never takes a request, so it
    outlives that. A window then holds three X connections.
  - **Core key events on the window.** The tap selects `KeyPress`, `KeyRelease` and focus events on the window; each
    client has its own event mask on a window, so winit's own key events still arrive, in the same order. It turns
    on XKB's detectable autorepeat for its own client, so a held key sends presses only, which the record rule
    drops.
  - **The keymap is XKB's own tables** (`GetMap` with `GetNames`), resolved in Rust (`XkbMap`, `x11/keymap.rs`): no
    library, no compile, no `unsafe`. A core event's state carries the keyboard group, so a layout switch needs no
    read; `NewKeyboardNotify` or `MapNotify` asks for one, and the old map serves until it arrives. `mods_now`
    follows XKB's `StateNotify`. The keycode less 8 is the evdev code the main twins are found by.
  - **A helper thread does every wait.** `witty-x11-keys` connects, sets the tap up and reads each new keymap, at most
    one job at a time, every wait ended by `KEYS_DEADLINE` (5 s: over `ssh -Y` the setup is five round trips). The
    window thread only takes the job's outcome and the events that have arrived (`poll_for_event`, at most 8192 a
    frame); it never connects, sends a request or waits. A failed job, or a lost connection, is tried again on the
    raise's backoff (1 s, doubling to 60 s). A refusal for good (no XKB, no detectable autorepeat, the window gone)
    ends the tries for the tap's life. While the tap is off it warns once, and keys go as without a tap.
- **Records are matched, not trusted.** The client matches each record to the egui key event it predicts (Keypad 4
  with Num Lock predicts `Num4`, without it `ArrowLeft`; a main twin predicts its own place), skipping records egui
  never reported. A press takes its record whatever egui's repeat flag says, and the router keeps each held press
  under its record's code, so two held twins keep their own presses, repeats and releases; a release ends the press
  with its code. A record unmatched by the end of the frame after the one it was drained in is dropped. A record may
  also come a frame after its event (on X11 records and events come on two connections); it is then spent on that
  event. A frame's late records are the last of its records, so they are spent on that frame's last events, in
  order; an event that never had a record (in the first frame after the window gets the keyboard back) is passed
  over, unless the next frame's own records may be of the same key. Only the record of a press that came up in its
  own frame may still tag a later press. An unmatched press goes exactly as before this ADR. Repeats have no record
  and take the name of their press. Keypad `*` is matched to its `Text`, repeats while held, and is released by its
  release record. The full rules are in the docs of `key_tags.rs` (`KeyTagger`) and `input_router.rs` (`KeyRouter`).
- **Modifier sources.** Shift, Alt and Ctrl come from egui's event. Super, Hyper, Meta, Caps Lock and Num Lock come
  from the press's record (a keypad key's or a main twin's), else from the tap's state at the frame, which a modifier
  pressed or released later in the same frame has already changed. Hyper is reported only when it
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
  release) and a direct winit dependency in `witty-ui`. Rejected for now: the per-frame bits differ only when a
  modifier or lock changes between two presses inside one frame.
- **No xkb: the evdev keypad block for location, real modifiers Mod2 and Mod4 for Num Lock and Super.** Cheaper, but
  wrong on keymaps that move modifiers or keypad keysyms, and it can never report Hyper or Meta.
- **The `xkbcommon` crate.** A safe API, but a new crate in the lock and a link-time dependency on libxkbcommon.
- **A second, independent Wayland session for keys.** Decoupled from activation, at the cost of another registry
  roundtrip at window start and a copy of the adoption code; the owner chose to extend the existing listener.
- **The port in `witty-core`.** Ports usually live there, but this one is client input plumbing, not domain; it would
  add a `witty-platform` to `witty-core` edge and keyboard types to the domain crate.
- **Keypad records only, with the client guessing held twins from egui's repeat flag** (#363's first option).
  Fixes the main key pressed first, then the keypad key; the other order stays wrong, since the main key's press
  cannot be told from the keypad key's autorepeat.
- **Records for autorepeats.** The client could not tell an autorepeat's record from a twin's press's, and telling
  those apart is what the records are for.
- **X11: XI2 key events on the window.** Measured on Xvfb: once a client takes a key as an XI2 event, the server skips
  its core event, and winit 0.30 reads core key events, so the window got no key at all.
- **X11: XI2 raw events on the root window.** Every key typed in any X window, with no modifiers; ADR-0038 rejected
  them for input times for the same reason.
- **X11: `libxkbcommon-x11` for the keymap.** Already locked (winit needs it), but it wants a libxcb connection: x11rb's
  `allow-unsafe-code`, a second C library, new `unsafe`, and waits no deadline ends.
- **X11: the raise's connection, or a connect on the window thread.** Sharing the raise's connection, a failed raise
  turns the keypad off, and connecting again would block a frame for up to the raise's 500 ms. Connecting on the
  window thread, a window opens up to a second later over a slow link, and each retry costs a frame.

## Consequences
- On Wayland and X11, DECKPAM works with Num Lock off; kitty-protocol programs get keypad codes, Super, Hyper and
  Meta chords (where the desktop passes them) and the lock bits. Windows and macOS keep the old keys until their taps
  exist.
- Every eframe upgrade re-checks the predicted-key table against egui-winit and winit's keysym mapping; a wrong row
  costs that key its keypad name, never a wrong key.
- A main key and its keypad twin held together keep their own presses, repeats and releases, in either order. The
  limits, each from the tagger's rules:
  - When a held key's autorepeat and its twin's press come in one frame, the autorepeat may take the twin's record;
    each still types once, and every later repeat and release is right.
  - A record lost or more than a frame late can leave a twin down in the program until the next press and release
    at its place that has no record. So can records a frame late in one order, the shortest that does it: one twin
    held while the other goes down, both come up and either goes down again, in one frame, all four records late.
  - Keypad `+` has no main twin by place. A main key that types `+` is told apart from it only where it stands on a
    twin's place (Shift+`=` on a US keyboard, Keypad `=`'s twin); a layout's own `+` key makes no record, and pressed
    while Keypad `+` is held, egui calls it a repeat.
  - Main twins assume evdev keycodes: on X11, those of Xorg's evdev and libinput drivers and Xwayland. A server with
    the legacy `kbd` driver's keycodes would name the wrong twins; keypad keysyms are unaffected.
- What Shift does to a keypad digit is the keymap's choice. In the default keymap of xkeyboard-config 2.49 Num Lock
  alone decides: with it on, Ctrl+Shift+keypad digit opens profiles; with it off, the chord reports a navigation key and
  fires that key's binding (Ctrl+Shift+Keypad 4 moves the tab left). With the option `numpad:pc`, Shift cancels Num
  Lock, and it is the other way round.
- On Wayland the keymap is compiled on the UI thread at window start and when the compositor sends a new one.
  Measured 2026-12-15 on a Ryzen AI Max+ 395 at the `powersave` governor (context, compile, states and modifier map,
  per keymap event): real keymaps (64 to 84 KB) took a median of 0.52 to 0.72 ms and 1.6 ms at worst; invented
  1 MiB keymaps (the cap) took 9 to 19 ms. winit compiles the same keymap on the same thread, so moving ours would
  save half at most, and only a keymap near the cap, which the compositor would have to send, could cost a frame. The
  X11 tap compiles nothing: on Xvfb `GetMap` and `GetNames` took 48 µs for 6 to 7 KB, on the helper thread.
- On X11 the tap's events wait for a frame. `StateNotify` is server-wide (a modifier typed in any program sends one),
  so while the window gets no frames they queue on the tap's socket and then in the X server's memory. Measured on
  Xvfb: 400,000 Shift toggles, 12.8 MB, held by the server and read back in 31 ms; typing in other programs makes
  about 230 KB an hour. The tap reads at most 8192 events a frame, so the first frames after a long stretch with none
  read a backlog: its modifiers are not the keyboard's now, and a key typed meanwhile has its record frames after
  its event. While a frame's read stops at that cap, `mods_now` says it cannot tell, the client remembers no event
  for a late record, and the key goes as without a tap; its record, when it comes, can still tag a later press of
  that key or its twin. Keys typed before the tap's connection is ready go as without a tap. Over `ssh -Y` the tap is
  NOT MEASURED.
- `WaylandSession` is the one place that touches the window's Wayland objects, and `X11Session` the one that holds
  the window's X11 connections; the trait seam for both their capabilities is #126's.

## Amendment (2026-12-10): application keypad mode and keypad `*`

- **Application keypad mode (DECKPAM).** "DECKPAM works with Num Lock off" (Consequences) holds for the keys whose
  keysym does not depend on Num Lock: the operators, Enter and `*` send their `SS3` codes. With Num Lock off, xkb's
  `KEYPAD` type turns the digit keys into `KP_Left`, `KP_Home`, `KP_Begin` and the rest, which the engine sends as the
  navigation keys (`CSI D`, `CSI H`, `CSI E`). With the option `numpad:pc`, Shift with Num Lock off gives the digit
  keysyms back, and those send their `SS3` codes with the Shift parameter; in the default keymap of xkeyboard-config
  2.49 Shift does not, and the digit keys never send `SS3` codes. With Num Lock on, every keypad key types plain text.
  This is xterm's behaviour with its default keyboard type, so the engine is not changed.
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

- 2026-12-16 (#361, #362, #363): X11 gets a key tap, both taps record the main twins of keypad keys, and the client
  matches a press to its record whatever egui's repeat flag says. Why: on X11 keypad keys arrived as main keys and
  the extra modifiers were never set (#361); egui's repeat flag cannot tell two held twins apart, so they swapped
  names (#363); and the keymap compile is now measured (#362). Replaced:
  - the title, "# 0033. A key tap on the window's Wayland session, with xkbcommon loaded at run time";
  - in Decision (a platform port):
    > `KeyRecord` (key,
    >   press or release, an opaque code, the modifiers at the event). `NoKeyTap` is the impl for X11, Windows and macOS
    >   until each gets its own.
  - in Decision (the Wayland impl):
    > an xkb state, and records each press whose keysym is a keypad keysym, and the release of each recorded press under
    >   its press's key, while the keyboard focuses the window's surface. The tracker remembers the recorded presses per
    >   keyboard (`witty_platform::HeldKeypadKeys`, a pure type in the platform port that an X11 tap can reuse); it forgets
    >   them when the keyboard leaves the window and when the tap turns off, and keeps them across a usable new keymap.
  - in Decision (modifier sources): "from the keypad record for a keypad press, else from the tap's state at the
    frame.";
  - in Decision (records are matched):
    > The client matches each keypad record to the egui key press it predicts
    >   (Keypad 4 with Num Lock predicts `Num4`, without it `ArrowLeft`), skipping records egui never reported. A record
    >   unmatched by the end of the frame after the one it was drained in is dropped. An unmatched press goes exactly as
    >   before this ADR. Repeats (synthesized by winit client-side, so they have no record) and releases take the name of
    >   their press.
  - in Alternatives considered:
    > - **An X11 tap now** (its own x11rb connection, XI2 key events, xkbcommon-x11 state). Deferred to a follow-up issue:
    >   about the size of the Wayland tap again, testable only under Xvfb or Xwayland.
  - in Consequences:
    > - On Wayland, DECKPAM works with Num Lock off; kitty-protocol programs get keypad codes, Super, Hyper and Meta
    >   chords (where the compositor passes them) and the lock bits. X11, Windows and macOS keep the old keys until their
    >   taps exist.

    > - A main-row key and its keypad twin pressed within one frame can swap names; each still types once.

    > - The keymap is compiled on the UI thread at window start and on a layout switch; the cost is not measured yet.

    > - `WaylandSession` is the one place that touches the window's Wayland objects; the trait seam for both its
    >   capabilities is #126's.

  Added, replacing no text: the Context paragraphs on X11's session and on egui's repeat flag; the Decision bullets
  "What a tap records" and "The X11 impl"; the Alternatives on keypad records only, records for autorepeats, and the
  four X11 options; and the Consequences bullet on the X11 tap's events waiting for a frame.

- 2026-12-31 (#863): what Shift does to a keypad digit depends on the keymap. Why: the text took the classic `KEYPAD`
  type for xkb's default; in xkeyboard-config 2.49 that type comes with the option `numpad:pc`. The decision
  stands: records and shortcuts follow the keysym the keymap gives. Replaced:
  - in Consequences:
    > - With Num Lock on, Shift cancels Num Lock in xkb's default keypad type, so Ctrl+Shift+keypad digit reports a
    >   navigation key and fires that key's binding (Ctrl+Shift+Keypad 4 moves the tab left), not a profile. With Num Lock
    >   off, Ctrl+Shift+keypad digit opens profiles.
  - in Amendment (application keypad mode):
    > Shift with Num Lock off gives the digit keysyms back, and those send
    >   their `SS3` codes with the Shift parameter.
