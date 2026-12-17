# 0049. Application keypad mode follows xterm, and keypad `*` takes its record's modifiers

- Status: Accepted; revised 2026-12-16 (#361)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0033 reads keypad keys from the window's Wayland session through xkb and says "On Wayland, DECKPAM works with Num
Lock off". On xkb layouts Num Lock off turns the keypad's digit keys into navigation keysyms, so under DECKPAM they
send navigation keys, not their `SS3` codes. And egui reports keypad `*` as text only, with no modifiers, so
ADR-0033's "Shift, Alt and Ctrl come from egui's event" gave it none. The owner asked for both to be recorded
(2026-12-10, #331); they were, as an amendment on ADR-0033's status line and an "Amendment" section in its body.

## Decision
This supersedes ADR-0033's Consequence "On Wayland, DECKPAM works with Num Lock off" as to the digit keys, and its
"Shift, Alt and Ctrl come from egui's event" for keypad `*`.

- **Application keypad mode is xterm's with its default keyboard type; the engine does not change.** Under DECKPAM the
  operators, Enter and `*`, whose keysyms do not depend on Num Lock, send their `SS3` codes. With Num Lock off, xkb's
  `KEYPAD` type makes the digit keys `KP_Left`, `KP_Home`, `KP_Begin` and the rest, which the engine sends as
  navigation keys (`CSI D`, `CSI H`, `CSI E`); Shift with Num Lock off gives the digit keysyms back, which send their
  `SS3` codes with the Shift parameter. With Num Lock on, every keypad key types plain text.
- **Keypad `*` takes Shift, Alt and Ctrl from its keypad record** (or, for a repeat or release, from the key tap's
  state at the frame). Every other key keeps egui's three bits.

## Alternatives considered
- **Make DECKPAM send `SS3` for the digit keys whatever Num Lock says.** A departure from xterm that programs written
  against xterm do not expect.
- **Keypad `*` with no modifiers.** Ctrl+Keypad `*` and the like would reach programs as a bare `*`.

## Consequences
- Code: the keypad's legacy and kitty forms (`crates/jetty-vt/src/input/keymap.rs`, `legacy.rs`); the taps' keysyms
  (`crates/jetty-platform/src/keys/keysyms.rs`); `KeyRouter::send_text_keypad` (`crates/jetty-ui/src/input_router.rs`)
  and `KeyTagger::tag_text` (`crates/jetty-ui/src/key_tags.rs`).
- Tests: `keypad_keys` and `keypad_navigation_keys_act_as_cursor_keys` (`crates/jetty-vt/src/input/legacy.rs`);
  `keypad_follows_deckpam` (`crates/jetty-vt/tests/input.rs`); `keypad_four_with_num_lock_is_kp4_with_the_num_lock_bit`,
  `keypad_four_without_num_lock_is_kp_left` and `shift_keypad_four_with_num_lock_is_kp_left`
  (`crates/jetty-platform/src/wayland/keys/tests.rs`);
  `keypad_multiply_tapped_with_alt_while_keypad_begin_repeats_goes_with_alt`,
  `keypad_multiply_types_as_a_keypad_key` and `a_keypad_repeat_carries_the_mods_of_its_frame`
  (`crates/jetty-ui/src/app/keypad_tests.rs`).
- Shift with Num Lock off giving the digits back is xkb's `KEYPAD` type; no test here pins it.
- The user guide states the keypad rules (`docs/user/keyboard.md`).

## Revisions

- 2026-12-16 (#361): the keypad keysyms moved to a module both key taps share. Why: X11 gained a key tap that names
  keys by the same keysyms. Replaced, in Consequences (code):
  > the tap's keysyms
  >   (`crates/jetty-platform/src/wayland/keys.rs`);
