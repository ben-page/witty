# Key Handling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Flagged for the owner (settled here, visible to users):** after #365, Ctrl+Shift+keypad digit **with Num Lock on**
stops opening profiles. In xkb's default keypad type, Shift cancels Num Lock: the repo's own fixture pins Shift+Keypad 4
with Num Lock as `KP_Left` (`crates/jetty-platform/src/wayland/keys/tests.rs:101`,
`shift_keypad_four_with_num_lock_is_kp_left`). So egui reports End, Left and so on, and the fixed matcher sends them to
their own bindings. For example, Ctrl+Shift+Keypad 4 then moves the tab left (`ctrl+shift+left`), as the main Left key
does. With Num Lock off, Shift gives the digits back, and Ctrl+Shift+keypad digit opens profiles. #365's last line
("Ctrl+Shift+Keypad 1 with Num Lock on keeps firing Ctrl+Shift+1") assumed otherwise, NOT MEASURED. This plan follows
the issue's rule, not that line.

**Goal:** Three key-handling bugs. A navigation key that sits on a digit's place fires no digit shortcut (#365). A
main-row digit and its keypad twin, held together, each release under their own name (#363). The Wayland key tap
names each release by its press and records only the releases of presses it recorded (#364), through a tracker that
the X11 tap (#361) can reuse.

**Architecture:**
- #364: a pure, public `jetty_platform::HeldKeypadKeys` (code → keypad key, capped, reserved once), in
  `crates/jetty-platform/src/keys/held.rs`. `wayland/keys.rs`'s `KeyTracker` keeps one per keyboard: a release becomes
  a record only for a code whose press it recorded, named by that press.
- #363: the client's `KeyTagger` keeps a second `HeldKeypadKeys`, filled from the drained records (which keypad keys the
  tap says are down). `KeyRouter` keeps up to two held presses per egui key, a main-row one and a keypad one. When both
  are held, an egui release goes to the keypad press if the tap no longer holds that keypad key, and to the main-row
  press otherwise.
- #365: one predicate, `shortcuts::digit_by_position`, matches a digit by place only when the press's own key is a
  character key. The matcher and the Settings recorder both use it. The router also fires no binding for a press the
  tap names Keypad Begin.

**Tech Stack:** Rust 1.100, edition 2024, egui 0.38 key events (as pinned in `Cargo.lock`). No new dependency.

**Spec:**
- #365 "A keypad navigation key fires a digit shortcut": `KeyMatch::Physical` (`shortcuts.rs:82`) checks only that the
  chord is a digit and that the physical key's name matches. egui gives a keypad key the main-row digit as its physical
  key. Wanted: "a key that types a digit or sits on the digit row still matches digit chords by position… A press
  whose own key is a navigation key (End, Home, an arrow, Page Up/Down, Insert, Delete) is not matched by position, so
  it fires only bindings for that key… Keypad Begin… only the Wayland key tap can tell it apart."
- #363 "Holding a main-row digit and its keypad twin together can release with the wrong key name": the router has one
  held entry per egui key (`input_router.rs:72`). Wanted: "each held press keeps its own name until its own release".
- #364 "The Wayland key tap names a key's release by the keysym at release time" (`wayland/keys.rs:218-233`). Wanted:
  "each keyboard's tracker remembers the codes whose press it recorded, records the release of exactly those codes
  under the press's key, and ignores other releases". The press tracker must be reusable by the X11 tap (#361).
- Not in scope: #578 (Ctrl+= fires `plus` and `equals` bindings), which waits for the settings-profiles-editor branch.

**Binding:** `docs/engineering/standards.md` §1.3 (file size, conformance), §2 (errors, no `unwrap`), and the
hot-path rules (no per-frame allocation); ADR-0033 and ADR-0049.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #365's rule for matching by place | Any press whose physical key is a digit. | By place only when egui's own key is a character key (`crate::input::may_type_text`). The place match exists to recover a digit whose *character* the layout changed. A named key (End, Left, Enter, F1) never stands for a digit. | A list of navigation keys: a non-character key left off the list still fires a digit shortcut, and the list has to follow egui's `Key` enum. |
| The Settings recorder | Records Ctrl+Shift+Keypad End as `ctrl+shift+1` (`recorder.rs:38`). | It uses the same `digit_by_position` and records `ctrl+shift+end`. The recorder must name a press the way the matcher fires on it. | The recorder writes a chord that the matcher no longer fires for that key. |
| Keypad Begin on Wayland | A tagged Begin press is egui's `Num5`: Ctrl+Alt+Begin goes to tab 5. | A press tagged `KeypadKey::Begin` fires no binding (no chord can name Begin). It goes to the program as `KpBegin`. Wayland only; X11 follows with #361. | Begin stays the one keypad navigation key that fires a digit shortcut. |
| Where the press tracker lives | No tracker. | A public pure type in the platform port, `HeldKeypadKeys`. Its users are the Wayland tracker, the client's tagger (#363) and, later, the X11 tap. Cap 32 codes, oldest dropped, capacity reserved once. | One private copy per adapter plus one in the client: three copies of one rule. |
| When the tracker forgets | n/a | It clears on `leave` and whenever the tap turns off (an unusable keymap). It keeps its codes across a usable new keymap: a held key's release keeps its press's name. A second press of a held code renames it (a release was missed). | Keeping codes across `leave`: a release after re-entering is recorded for a press the client already forgot. |
| Which twin an ambiguous release belongs to | One entry, overwritten. | The tap's held state decides it. A record drained no later than egui's release gives the right name. A record drained later swaps the two names, and each key still releases once. Both come from one socket read (ADR-0033's session); NOT MEASURED. | Delaying the release one frame for a late record: more state and a later release, for a rare case. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh key-handling` (`~/Solutions/jetty-key-handling`, branch
  `plan/key-handling`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit; report counts ("Passed: N, Failed: 0").
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-ui`, `jetty-platform`, `adr`). Stage by path. Every commit carries
  `Refs #N` for its issue(s).
- Moves are pure: moved tests keep their names and assertions; only `use` lines change.
- No `unwrap`/`expect` outside tests. No sleep in a test. Nothing allocates per frame: `HeldKeypadKeys` reserves its
  capacity once and never grows.
- Do not make #578 harder: `chord_matches_by`'s `plus` arm and `key_name` stay as they are.
- `docs/user/keyboard.md` is in the in-flight tab-bar branch, so this plan does not edit it. Its text ("the digit row
  (or keypad) key that types that digit") already states #365's rule.
- **Untouched**, at every task:
  `git diff main...HEAD -- scripts tools apps crates/jetty-core crates/jetty-config crates/jetty-server crates/jetty-vt
  crates/jetty-term crates/jetty-context crates/jetty-render crates/jetty-tray crates/jetty-dbus
  crates/jetty-platform/src/x11 crates/jetty-platform/src/wayland/mod.rs crates/jetty-platform/src/wayland/seat.rs
  crates/jetty-ui/src/app crates/jetty-ui/src/pointer.rs crates/jetty-ui/src/pointer crates/jetty-ui/src/select_mode.rs
  crates/jetty-ui/src/select_mode crates/jetty-ui/src/menus.rs crates/jetty-ui/src/menus crates/jetty-ui/src/overview
  crates/jetty-ui/src/chrome.rs crates/jetty-ui/src/chrome crates/jetty-ui/src/tabs.rs crates/jetty-ui/src/tabs
  crates/jetty-ui/src/settings_dialog.rs crates/jetty-ui/src/settings_dialog/shortcuts.rs
  crates/jetty-ui/src/settings_dialog/shortcuts crates/jetty-ui/src/settings_state crates/jetty-ui/src/input.rs
  crates/jetty-ui/src/key_tags/tests.rs crates/jetty-ui/src/test_events.rs crates/jetty-ui/src/app/test_support.rs
  docs/user docs/engineering docs/superpowers/specs` prints nothing.
- **Allowed:** `git diff --name-only main...HEAD` lists only:
  - in `crates/jetty-ui/src/`: `shortcuts.rs`, `shortcuts/tests.rs`, `input_router.rs`, `input_router/tests.rs`,
    `input_router/tests/*.rs`, `key_tags.rs`, `settings_dialog/recorder.rs`;
  - in `crates/jetty-platform/src/`: `lib.rs` (one re-export line), `keys.rs`, `keys/held.rs`, `wayland/keys.rs`,
    `wayland/keys/tests.rs`, `wayland/keys/tests/*.rs`;
  - `docs/adr/0033-a-key-tap-on-the-window-wayland-session.md`, and this plan.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into this file as "## Ledger of rulings" at the
  end, and report it.

## Review Focus

1. **Num Lock on, Ctrl+Shift+keypad digit.** egui reports a navigation key (see the flag above), so the press reaches
   that key's binding, not a profile. Task 3's `ctrl_shift_keypad_left_moves_the_tab_not_profile_four` pins it.
2. **Digits that must still match by place:** US `!` on the 1 key, AZERTY `-` on the 6 key, and a keypad digit that
   types its digit (`Key::Num1` on `Num1`). Existing tests in `digit_chords_match_the_physical_key_first` cover them.
   Task 3 adds the keypad case.
3. **Twins released in the same frame,** with the keypad's record drained at the frame's start. Both releases go, each
   name once; their order may be swapped. Task 4's `twins_released_in_one_frame_each_release_once` pins it.
4. **A keypad key held across focus loss.** After `leave` and a new `enter`, its release makes no record. In the
   client, `forget` drops both twins. Task 2 and Task 4 pin each side.
5. **The late-record swap** (a release record drained after egui's release). It is documented in ADR-0033's
   Consequences by Task 5 and not tested: no test can order two sockets. The owner's #496 rerun covers it by hand.

## File structure (after Task 5)

| File | Holds |
|---|---|
| `jetty-platform/src/keys/held.rs` | `HeldKeypadKeys`, `MAX_HELD_KEYPAD_KEYS`, and their unit tests |
| `jetty-platform/src/wayland/keys.rs` | `KeyTracker` with a `HeldKeypadKeys`; `key` names releases by press |
| `jetty-platform/src/wayland/keys/tests.rs`, `tests/taps.rs`, `tests/releases.rs` | tracker tests; `KeyTaps` tests (moved); #364's tests |
| `jetty-ui/src/shortcuts.rs`, `shortcuts/tests.rs` | `digit_by_position`; the tests, moved, plus #365's |
| `jetty-ui/src/input_router.rs`, `input_router/tests.rs`, `tests/{text,presses,keypad}.rs` | twin slots, the Begin rule; the tests, split by topic |
| `jetty-ui/src/key_tags.rs` | `KeyTagger` keeps the tap's held keys; `tap_holds` |

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts in the ledger, and these
      too: `cargo test -p jetty-ui --lib shortcuts::`, `cargo test -p jetty-ui --lib input_router::`,
      `cargo test -p jetty-ui --lib key_tags::`, `cargo test -p jetty-ui --lib settings_dialog::recorder`,
      `cargo test -p jetty-platform --features wayland --lib keys::`.
- [ ] `git log --oneline aba7ddb1..main -- crates/jetty-ui/src/{shortcuts,input_router,key_tags}.rs
      crates/jetty-ui/src/settings_dialog/recorder.rs crates/jetty-platform/src/keys.rs crates/jetty-platform/src/wayland/keys.rs
      crates/jetty-platform/src/wayland/keys`. Read each listed diff and adjust the tasks with a ruling. If the
      settings-profiles-editor branch has landed, check whether it calls `is_digit` or `key_name` in a new place that
      needs `digit_by_position` instead.
- [ ] Re-locate with grep and record in the ledger:
      - `KeyMatch::Physical =>` (`shortcuts.rs:82`);
      - `held: HashMap` (`input_router.rs:72`) and `fn shortcut(` (`:313`);
      - `KeyAction::Release => {}` (`key_tags.rs:127`);
      - `let keysym` (`wayland/keys.rs:224`);
      - `let digit` (`recorder.rs:38`);
      - the `#[cfg(test)]` lines (`shortcuts.rs:177`, `input_router.rs:365`).
- [ ] `wc -l` the files this plan edits. Record the sizes.

## Task 1: Test files split before they grow (pure moves)

- **Files:**
  - Create: `crates/jetty-ui/src/shortcuts/tests.rs`, `crates/jetty-ui/src/input_router/tests.rs`,
    `crates/jetty-ui/src/input_router/tests/{text,presses,keypad}.rs`, `crates/jetty-platform/src/wayland/keys/tests/taps.rs`.
  - Modify: `shortcuts.rs`, `input_router.rs`, `wayland/keys/tests.rs`.
- **Requirement:**
  - `shortcuts.rs`'s test module (`:177` to the end) moves whole to `shortcuts/tests.rs`.
  - `input_router.rs`'s test module (~910 lines) moves out, and no file is left over 400 lines:
    - `tests.rs` keeps the helpers (`run_with` … `named`), `clipboard_events_are_ignored` and
      `resize_keys_map_arrows_steps_and_finish`, with `mod text; mod presses; mod keypad;`;
    - `text.rs` takes `a_bare_letter_binding_takes_the_letter` through `text_too_long_for_a_key_event_is_sent_as_text`;
    - `presses.rs` takes `release_of_a_sent_press_is_sent` through `paste_binding_and_shift_insert_paste`;
    - `keypad.rs` takes `a_tagged_press_goes_as_its_keypad_key_with_its_text` through
      `a_tagged_press_a_shortcut_takes_fires_the_shortcut`, with `tagger_with` and `multiply_record`.
    - Helpers become `pub(super)` where a child file needs them.
  - `wayland/keys/tests.rs` moves `taps` and the four `KeyTaps` tests (`:380` to the end) to `tests/taps.rs`.
- [ ] Move. The test counts from Task 0 are unchanged, per module path. Run the Untouched and Allowed checks, then
      `scripts/check.sh`. Two commits:
      - `refactor(jetty-ui): the shortcut and key router tests load from their own files` (`Refs #363 #365`);
      - `refactor(jetty-platform): the key taps' tests load from their own file` (`Refs #364`).

## Task 2: The key tap records a release only after its press, under the press's key (#364)

- **Files:** Create `crates/jetty-platform/src/keys/held.rs`, `crates/jetty-platform/src/wayland/keys/tests/releases.rs`.
  Modify `keys.rs`, `lib.rs` (the `pub use keys::{…}` line), `wayland/keys.rs`, `wayland/keys/tests.rs` (one `mod`
  line), `wayland/keys/tests/taps.rs`.
- **Interfaces (produces):**
  - `pub const MAX_HELD_KEYPAD_KEYS: usize = 32;`
  - `#[derive(Debug, Clone)] pub struct HeldKeypadKeys`. `Default` reserves `MAX_HELD_KEYPAD_KEYS` once.
    - `pub fn press(&mut self, code: u32, key: KeypadKey)`: a held code is renamed `key`; when it is full, the oldest
      code is forgotten.
    - `pub fn release(&mut self, code: u32) -> Option<KeypadKey>`: the key `code`'s press named, forgotten; `None`
      when the code is not held.
    - `pub fn holds(&self, key: KeypadKey) -> bool`.
    - `pub fn clear(&mut self)`.
    - `pub fn capacity(&self) -> usize`, for the no-allocation tests.
  - Re-exported from `lib.rs` with the other key types. Pure: no `cfg`, so `jetty-ui` uses it on every target.
  - `KeyTap`'s contract doc (`keys.rs`) gains one sentence: a release record names the key its press record named, and
    only a recorded press gets one.
- **Behaviour (`KeyTracker`):**
  - A press: as today, plus `held.press(code, key)`.
  - A release: while focused and with the tap on, `held.release(code)` names the record. The keysym is not looked up.
    The record's mods are the state's now.
  - `leave` and the tap going off (`keymap_unusable`, or a keymap that fails to compile) call `held.clear()`. A usable
    new keymap keeps the held codes.
- **Tests:**
  - In `keys/held.rs`:
    - `a_release_names_its_press_once`: `press(76, Kp5)`; `release(76) == Some(Kp5)`; a second `release(76) == None`.
    - `a_release_of_a_code_never_pressed_is_none`.
    - `a_second_press_renames_the_code`: `press(75, Kp4)`, `press(75, Left)` → `release(75) == Some(Left)`.
    - `holds_answers_by_key_until_its_last_code_is_released`: Kp5 on codes 76 and 300; still held after one release,
      not after both.
    - `past_the_cap_the_oldest_code_is_forgotten_without_allocating`: `capacity()` taken first; codes
      `0..=MAX_HELD_KEYPAD_KEYS`; `release(0) == None`; the last code is still held; `capacity()` unchanged.
    - `clear_forgets_every_code`.
  - In `wayland/keys/tests/releases.rs` (state: `tracker(SHARED)` and the masks from `tests.rs`):
    - `a_release_takes_its_presss_key_after_the_modifiers_change`:
      - `modifiers(0,0,MOD2,0)`, then a press of `KP_4` gives `Kp4`;
      - `modifiers(SHIFT,0,MOD2,0)`, then the release gives `rec(Kp4, Release, KP_4, SHIFT|NUM_LOCK)`.
      - Today it gives `Left`. Break: name the release by the keysym again.
    - `a_release_with_no_recorded_press_makes_no_record`. Three cases, each `None`:
      - (a) A press of `KP_4` before `enter`, then `enter`, then the release.
      - (b) A recorded press, `leave`, `enter`, the release.
      - (c) A recorded press, `keymap(b"")`, `keymap(SHARED)`, the release.
      - Break: drop the `clear` on `leave`; case (b) fails.
    - `a_usable_new_keymap_keeps_a_held_press`: a press of `KP_4` with Num Lock, `keymap(OWN)`, then the release is a
      `Kp4` record.
  - In `tests/taps.rs`: `a_release_on_another_keyboard_makes_no_record`. On `taps(&[SEAT_A, SEAT_B])`, A presses
    `KP_4` and B releases `KP_4`; the drain holds only A's press.
  - Adjust `the_record_queue_keeps_the_newest`: today its first event is a release with no press. Keep 65 events and
    the `events[1..]` assertion, but make every release follow a press of its code. Record this as a ruling.
- [ ] Write the tests. `cargo test -p jetty-platform --features wayland --lib keys::` fails to compile.
- [ ] Implement. The same command passes; record the counts. Show each named break failing, then revert.
      `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-platform --no-deps --features wayland`. Run the Untouched check,
      then `scripts/check.sh`.
- [ ] Commit: `fix(jetty-platform): the key tap records a release only after its press, under the press's key`
      (`Refs #364`). The body names the case it fixes: Keypad `*` released under Ctrl+Alt.

## Task 3: A navigation key on a digit's place fires no digit shortcut (#365)

- **Files:** Modify `crates/jetty-ui/src/shortcuts.rs`, `shortcuts/tests.rs`, `settings_dialog/recorder.rs`,
  `input_router.rs` (`fn shortcut`), `input_router/tests/{presses,keypad}.rs`.
- **Interfaces:**
  - `pub(crate) fn digit_by_position(key: Key, physical: Option<Key>) -> Option<&'static str>`: the digit name (`"0"`
    to `"9"`) of `physical`, when `crate::input::may_type_text(key)`; else `None`.
  - The `KeyMatch::Physical` arm becomes `digit_by_position(key, physical) == Some(chord.key.as_str()) && chord.shift
    == mods.shift`.
  - `read_press` takes `digit_by_position(key, physical)` in place of its `let digit` line.
  - `shortcut(press, …)` returns `None` first when `press.keypad == Some(KeypadKey::Begin)`.
- **Tests:**
  - `shortcuts/tests.rs`, `a_navigation_key_on_a_digit_place_matches_only_its_own_key`:
    - for each (key, place) of (Insert, Num0), (End, Num1), (ArrowDown, Num2), (PageDown, Num3), (ArrowLeft, Num4),
      (ArrowRight, Num6), (Home, Num7), (ArrowUp, Num8) and (PageUp, Num9), under `default_bindings()` with Ctrl+Alt,
      the result is `None`. Today it is the `GoToTab` of that digit.
    - With user bindings `ctrl+shift+1 → NewTab` and `ctrl+shift+end → Copy`, `(End, Some(Num1), CTRL_SHIFT)` is
      `Some(Copy)`.
    - Adversarial: `(Enter, Some(Num1))` and `(F1, Some(Num1))` under `ctrl+alt+1` are `None`.
    - Still matching: `(Num1, Some(Num1), ctrl_alt)` is `GoToTab1` (a keypad 1 that types 1).
    - `chord_matches(&chord("ctrl+alt+1"), Key::End, Some(Key::Num1), ctrl_alt)` is `false`. This is the palette's
      path.
  - `recorder.rs` gets two cases: `(End, Some(Num1), ctrl+shift)` records `ctrl+shift+end`, and
    `(ArrowLeft, Some(Num4), ctrl+alt)` records `ctrl+alt+left`.
  - `input_router/tests/presses.rs`, `ctrl_shift_keypad_left_moves_the_tab_not_profile_four`: `run_bound` with the
    event `Key::ArrowLeft` on `Some(Key::Num4)` with Ctrl+Shift, under `default_bindings()` and profiles
    `[(ctrl+shift+4, 3)]`, gives `[Routed::Action(MoveTabLeft)]`. Today it gives `Profile(3)`.
  - `input_router/tests/keypad.rs`, `a_keypad_begin_press_fires_no_digit_shortcut`:
    - `Num5` with Ctrl+Alt tagged `Begin` goes as `KpBegin` with Ctrl+Alt's bits, no action.
    - The same press untagged, or tagged `Kp5`, is `Action(GoToTab5)`.
- **Breaks:** drop the `may_type_text` condition, then drop the Begin guard; each fails its tests.
- [ ] Write the tests. `cargo test -p jetty-ui --lib -- shortcuts:: input_router:: recorder` fails (compile or assert).
- [ ] Implement. Update `match_action`'s and `chord_matches`' docs, and `read_press`'s doc ("a digit is read by its
      place" now holds only for a character key). Pass; record counts; show the breaks. Run the Untouched check, then
      `scripts/check.sh`.
- [ ] Commit: `fix(jetty-ui): a navigation key on a digit's place fires no digit shortcut` (`Refs #365`). The body
      carries the Num Lock on consequence from the flag above.

## Task 4: A main-row digit and its keypad twin release under their own names (#363)

- **Files:** Modify `crates/jetty-ui/src/key_tags.rs`, `input_router.rs`, `input_router/tests/keypad.rs`.
- **Interfaces:**
  - Consumes `jetty_platform::HeldKeypadKeys` (Task 2).
  - `KeyTagger` gains `tap_held: HeldKeypadKeys`:
    - `begin_frame` calls `press(code, key)` for every press record and `release(code)` for every release record. The
      existing Keypad `*` pairing stays.
    - `forget` clears it.
    - `pub(crate) fn tap_holds(&self, key: KeypadKey) -> bool`.
    - The module and `begin_frame` docs stop saying that other release records are ignored.
  - `KeyRouter.held`: per egui key (physical, else logical), at most one untagged press and one tagged press, and
    which of them came last. The shape is the implementer's.
    - `owed_release`: with one held, release it, as today. With both, release the keypad one if
      `!tagger.tap_holds(its key)`, else the main-row one.
    - A repeat goes as the last press of that key.
    - `forget` drops both.
- **Tests (in `input_router/tests/keypad.rs`).** State: `tagger_with(&[Kp5 press record, code 76])` and a
  `KeyRouter`. Frame 1 has a tagged `Num5` press with `text("5")`, then an untagged `Num5` press with `text("5")`.
  Each next frame pushes records to the kept `tap`, calls `tagger.begin_frame`, then `run_frame`.
  - `the_keypad_twin_released_first_releases_as_the_keypad_key`:
    - Frame 2 has the Kp5 release record and one `release(Num5)`: `[keypad(Kp5, 0, Release, "")]`.
    - Frame 3 has `release(Num5)`: the main-row `'5'` release, as `release_of_a_sent_press_is_sent` builds it.
  - `the_main_row_twin_released_first_releases_as_the_main_row_key`:
    - Frame 2 has no record: the `'5'` release.
    - Frame 3 has the record and a release: the Kp5 release.
  - `a_repeat_while_both_twins_are_held_goes_as_the_last_pressed`. Keypad then main row: the repeat is `'5'`. Main row
    then keypad: `Kp5`.
  - `twins_released_in_one_frame_each_release_once`: the record and two releases in one frame give exactly one Kp5
    release and one `'5'` release.
  - `forget_drops_both_twins_owed_releases`.
  - Break: `owed_release` takes the last-pressed twin. The first two tests fail.
- [ ] Write the tests. They fail as today (the second release is missing or misnamed).
- [ ] Implement. `cargo test -p jetty-ui --lib -- input_router:: key_tags::` passes, including
      `frames_allocate_nothing_once_warm` and `a_main_row_repeat_after_a_keypad_press_stays_the_main_row_key`.
      Show the break. Review `key_tags.rs`'s size against standards §1.3 (it is about 400 lines): split only if it now
      has two reasons to change, and record the decision. Run the Untouched check, then `scripts/check.sh`.
- [ ] Commit: `fix(jetty-ui): a held main-row digit and its keypad twin each release under their own name`
      (`Refs #363`).

## Task 5: ADR-0033 revised

- **Files:** `docs/adr/0033-a-key-tap-on-the-window-wayland-session.md`.
- [ ] Revise it in place, per `docs/rules/process/docs-and-rules.md`:
  - The status line gets `; revised 2026-12-14 (#363, #364, #365)`.
  - Decision, Wayland impl: "records each press and release whose keysym is a keypad keysym" becomes: each press whose
    keysym is a keypad keysym, and the release of each recorded press, under its press's key.
  - Decision, "Shortcuts match egui's keys as before": add that a digit matches by place only when egui's key is a
    character key, and that a press the tap names Begin fires no binding.
  - Consequences: add the twins' rule and its late-record limit (NOT MEASURED).
  - A `## Revisions` entry quotes each replaced line verbatim, with its section.
- [ ] `git grep -n 'release whose keysym' docs` finds no stale copy. Commit: `docs(adr): ADR-0033 records a release by
      its press and matches digits by place only for character keys` (`Refs #363 #364 #365`).

## Task 6: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Run `git log --oneline <old-base>..main --` on every Allowed
      path, and re-read each change against this plan; the pointer-select and settings-profiles-editor branches may
      have landed. Rebuild; run `scripts/check.sh` with every count, and the Untouched and Allowed checks.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, and each ruling. Commit:
      `docs(plans): the key handling plan's ledger of rulings` (`Refs #363 #364 #365`).
- [ ] Retire the plan, per `specs-and-plans.md`:
  - Walk it section by section. What shipped is in ADR-0033 (Task 5) and the module docs.
  - The X11 twin case (no tap, so no keypad slot) and the reuse of `HeldKeypadKeys` go to #361 as a comment.
  - `git grep -n 2026-12-14-key-handling` and de-link each hit.
  - Delete the file. The commit names the sha holding its last version: `docs(plans): retire the key handling plan`.
- [ ] Land: `scripts/land.sh` from the worktree. It prints `land: LANDED <sha> on main`.
- [ ] Close each issue, naming its tests:
  - `gh issue close 365 --comment "landed in <sha>: a press matches a digit chord by place only when its own key is a
    character key; a tapped Keypad Begin fires no binding"`;
  - `gh issue close 363 --comment "landed in <sha>: …"`;
  - `gh issue close 364 --comment "landed in <sha>: …"`.
- [ ] Comment on #361: the X11 tap reuses `jetty_platform::HeldKeypadKeys` for its releases. Untagged twins on X11
      still share one slot until it lands.
- [ ] Comment on #496 that the owner should rerun the hand check against `<sha>`. Rerun its four keypad steps, and add:
  - Num Lock off, Ctrl+Alt+Keypad 1: the tab does not change, and the program gets Ctrl+Alt+End.
  - Num Lock off, Ctrl+Alt+Keypad 5 (Begin): the tab does not change.
  - `printf '\e[>11u'; cat -v`: hold Keypad 5 and main-row 5 and release them in either order. Each release names its
    own key.
  - Same mode: press Keypad `*`, hold Ctrl+Alt, release `*`. A release of `*` shows.
  - Num Lock on, Ctrl+Shift+Keypad 4: the tab moves left.
- [ ] Remove the worktree and the `plan/key-handling` branch. Report the ledger, the counts, and Review Focus 5 as NOT
      MEASURED.

## Ledger of rulings

Base: `1a01e569` (rebased onto `77d49795` before closing; main touched none of the Allowed paths in between).
Task 0 counts: `scripts/check.sh` exit 0, Passed: 6149, Failed: 0, Ignored: 40. jetty-ui `shortcuts::` 68 (the filter
also matches `app::settings_dialog::tests::shortcuts`), `input_router::` 36, `key_tags::` 35, `settings_dialog::recorder`
1; jetty-platform `--features wayland` `keys::` 26. All of Task 0's re-located lines matched the plan; no change on the
plan's paths since `aba7ddb1`; the settings profiles editor had landed and adds no `is_digit`/`key_name` caller.

Rulings (deviation — reason — cost if wrong):

- R1: twin tests would go in `input_router/tests/twins.rs` if `keypad.rs` passed ~400 lines — §1.3 — moot after R10.
- R2: (PageUp, Num9) is `GoToLastTab` before the fix, not "GoToTab9" — the default binding of `ctrl+alt+9` — none.
- R3: the router's test helpers keep the plan's `pub(super)`, though children already see an ancestor's private items —
  the plan's text — 11 redundant visibility words.
- R4: `input_router/tests.rs` gained a `//!` doc beyond the pure move — the module-docs scan in `check.sh` requires
  it — none.
- R5: Task 2's RED was behavioural (4 failing tests), not the compile failure the plan names; every named break was
  shown failing — `held.rs` was written before the first run — none to the code.
- R6: `the_record_queue_keeps_the_newest` alternates a press and a release of one code: 65 events, `events[1..]` kept —
  the plan's adjustment — none.
- R7: `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-platform --no-deps` fails alone on `lib.rs:59` (`dup_master_fd`),
  a line this branch does not touch; the gate's workspace doc passes — not this plan's — see the closing report.
- R8: the `lib.rs` re-export is one `pub use` statement that rustfmt wraps — "one re-export line" read as one
  statement — none.
- R9: `ctrl_shift_keypad_left_moves_the_tab_not_profile_four` passed before the fix: actions match before profiles, so
  the logical `ArrowLeft` already fired `MoveTabLeft`; the plan's "today it gives `Profile(3)`" was wrong. Kept as a
  regression guard — none.
- R10: Task 4 (#363) descoped; #363 stays open. egui 0.38 rewrites `repeat = !keys_down.insert(key)`
  (`input_state/mod.rs:409-414`), so the second of two held twins reaches the router as a repeat (measured through
  `egui::Context::run_ui`); the planned slots never both fill. The fixes that remain (tagging a repeat a record
  predicts; the tap recording every press's code) change the tagger's or the tap's contract — an owner fork, put to
  #363 — #363 waits for a follow-up plan. Task 5 left the twins' rule out of ADR-0033; #496's twin step was dropped.
- R11: `docs/user/keyboard.md` states #365's rule though the plan kept it untouched — the tab-bar branch that owned it
  landed (`654e14fe`) — a one-paragraph conflict for a branch editing that section.
- Final review: `7c1809f3`'s body stated #364's case backwards; reworded on the unlanded branch (now the
  `fix(jetty-platform)` commit) — the commit message records why — none.
- Final review: a press of a held code whose keysym is no longer a keypad keysym keeps the stale entry — unreachable on
  a version-5 seat (no `repeated`; leave and tap-off clear), and forgetting it would strand Keypad `*`'s tagger entry,
  which pairs by code — a stale release name after a missed release.
- Final review: `HeldKeypadKeys` stays `pub` with `holds()` though only tests call `holds` — the plan made it the port's
  type; #363's follow-up and #361 consume it — an unused public method until then.
- Final review: kept `#[derive(Clone)]` (a clone would not keep the reserved capacity; nothing clones it), the release
  trace line's `keysym=None`, and no cross-reference from `digit_by_position` to the Begin guard (ADR-0033 states
  both) — none.

Not measured: every behaviour here was read or unit-tested, never seen in a running window (#496's rerun covers it).
