# Jetty Mode Stage 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Jetty mode's behaviour with built-in letters: an app-wide on/off switch (Ctrl+Shift+L, the Edit menu, a pill
on the bar), menu chords on Ctrl and Alt (Ctrl+T then N runs New Tab), faint letters that light while Ctrl or Alt is
held, darker menus, and every key given to the program while Jetty mode is off.

**Architecture:**
- **Today.** The bar's menus are built from plan 16's table (`CommandId`, `CommandSpec`, `WindowFacts`:
  `crates/jetty-ui/src/command.rs`, `command/specs.rs`, `menus/layout.rs`); letters are explicit where a spec sets
  `key`, else derived by `assign_letters` (`menus/tree.rs`), and pinned by `built_in_letters_are_pinned`
  (`menus/tests.rs`). Menu mode is a pure state machine (`menus/mode.rs`, `menus/mode/events.rs`) entered by the Alt
  tap, `menu_mode` (Ctrl+Shift+Space) or Alt+letter when `[menus] alt_letters` is on. The window routes keys by
  plan 17's `InputOwner` (`key_mode.rs`, `app/modes.rs`): `app/keys.rs::handle_keys` gives each unit to the keyboard
  mode (`mode_event`, menu mode included) before the input method, the shortcuts (`InputRouter::route` with
  `ClientApp::bindings`) and the terminal; under the Overview, `app/overview.rs::overview_keys` does the same.
- **After.** `jetty-config` gains `[menus] chord_modifiers` and `hints`, `toggle_jetty_mode`, the built-in top menu
  letters and the menu-chord clash check. Jetty mode is a `bool` each window holds (`ClientApp::jetty_mode`), loaded
  from `client-state.json` and kept in step by the server: a toggle saves the file and sends `SetJettyMode`; the
  server remembers the value while it runs and sends `JettyMode` to every window, the sender included, and to each
  window that attaches. Menu mode's input (`MenuInput`) carries which chord modifiers are live; the window passes
  none, no Alt tap and toggle-only bindings while Jetty mode is off, so the pure state machine never reads Jetty
  mode. The hints are a pure table (`menus/hints.rs`) the bar and the drop-downs read; the pill is its own widget.
- **Not changed:** the palette's own keys, dialogs, the search bar, select mode, resize mode's arrows and the
  Overview's own keys (spec: surfaces that own the keyboard keep their keys). Context menus get the darker look but
  no letters (no chord reaches them). Configurable letters, the Keyboard page and the first run are stage 2.

**Tech Stack:** Rust 1.100, edition 2024; egui 0.38; insta (snapshots). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-10-jetty-mode-design.md` (approved): read "Behaviour", "Hints",
"Configuration" and "Stages"; the spec wins where this plan is silent. Mockups (main checkout, not in git):
`.superpowers/brainstorm/4143355-1796998689/content/jetty-mode-pill-v2.html` (option A1),
`jetty-mode-hints-v2.html`, `jetty-mode-hints-v3.html` (option A). **Binding:** `docs/engineering/standards.md`,
ADR-0006 (vocabulary), ADR-0014 (one client process per window).

## Proposed built-in letters (for the owner)

The rules: a letter is a word start of its label wherever one is free; one letter means one verb across menus
(**c** Close, **n** New, **r** Rename, **m** Move, **w** with Profile); `c`, `d` and `z` are never top menu letters;
every letter is set explicitly and never depends on the window.

**Top menus: unchanged.** File `f`, Edit `e`, Pane `p`, Tab `t`, Workspace `w`, Help `h`, each the title's first
letter, none of `c`/`d`/`z`. Their cost, as the spec's first-run text already lists it: Ctrl+F, E, P, T, W and H are
readline's forward-char, end-of-line, previous-history, transpose, delete-word and backspace, and Alt+F/T are its
forward-word and transpose-words. The answers are the toggle, `chord_modifiers` and (stage 2) moving a letter.

**Entries: ten changes and one new entry** (★ changed, ✚ new):

| Menu | Entry | Now | Proposed | Why |
|---|---|---|---|---|
| File | Command Palette… | c | ★ **p** | **p**alette; frees `c` |
| File | Close Window | w | ★ **c** | **c** = Close, as in Pane and Tab |
| Edit | Paste Raw | w | ★ **r** | **r**aw (no word start of the label is `w`) |
| Edit | Select All | s | ★ **a** | **a**ll, as Ctrl+A selects all everywhere |
| Edit | Font Smaller | o | ★ **s** | **s**maller (freed by Select All) |
| Edit | Font Reset | r | ★ **0** | as Ctrl+0 resets the font in browsers and editors (freed `r` for Paste Raw) |
| Edit | Jetty Mode | — | ✚ **j** | **j**etty |
| Tab | New Tab with Profile › | t | ★ **w** | **w**ith Profile, as Pane › Split with Profile |
| Tab | Close Other Tabs | s | ★ **o** | **o**thers |
| Tab | Tab Style › | a | ★ **s** | **s**tyle |
| Tab | Tab Position › | o | ★ **p** | **p**osition |

Every other letter stays as `built_in_letters_are_pinned` holds it today: File n s q; Edit c p f m b d; Pane
s d w r p m a c (unchanged); Tab n r c h l m g e y; Workspace n r e w o m s p (unchanged); Help k u a (unchanged);
the submenus' rows (Wrap w, Scroll s, Top t, Bottom b, New Workspace n, list rows 1–9, 0, a–z) unchanged. The
lists' titles become explicit with the letters they derive today: Split with Profile w, Move Pane to Workspace m,
Go to Tab g, Recently Closed y, Switch to Workspace w, Move Tab to Workspace m.

## Owner decisions taken by this plan

| Decision | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|
| Where Jetty mode is stored | **`ClientState.jetty_mode` in `client-state.json` (default `true`), plus the server's in-memory value.** A window starts with the file's value (no flash of the wrong pill before the server answers); the server's value, once a window has set one, wins at attach and on every change, and is echoed to the sender so two windows that toggle at once converge on the server's last. No new store. | A server-owned store: one more file and port, and a window shows the default until the server answers. |
| A Ctrl or Alt key while menu mode is on, however it was entered | **Ends menu mode and goes on as if no menu were open, but never opens a menu**: it reaches the direct shortcuts and the terminal. One rule for the chord, the Alt tap and `menu_mode`. Key repeats are still dropped first, so a held Ctrl+T does not close its own menu. | Only for chord-opened menus: the Alt tap's menu mode keeps swallowing Ctrl+C, a second rule to explain. |
| Menu chords over the Overview | **On, except the Overview's own Ctrl+F** (its search). `MenuInput::kept` lists the chords a surface keeps; the Overview's handler reads the same constant. | Chords off over the Overview: Ctrl+T there does nothing, unlike the panes. |
| What still works while Jetty mode is off | **The toggle; every surface that owns the keyboard (dialogs, search bar, select mode, resize mode's arrows, the Overview's list, search and close chord).** The Overview's preview gives the Paste chord to its terminal, since that key would otherwise reach a terminal. | Keep Paste in the preview: one Jetty chord left on a terminal's keys while off. |
| `[menus] hints = "never"` | **No badge and no reserved space outside menu mode; in menu mode the bar shows lit letters as menu mode does today** (titles shift then, as today). A chord-opened menu's entries are lit. | Reserve the space with `never`: gaps by the titles for a user who asked for no hints. |
| What lights the bar | **Holding a configured chord modifier alone for 150 ms** (`HINT_LIGHT_DELAY`). Any key or pointer press while it is held puts it out until the modifier is released and pressed again; so does focus loss. Alt does not light when only Ctrl is a chord modifier. | Re-light after Ctrl+C while Ctrl stays down: the letters come on mid-typing. |
| Menu chords and profile shortcuts | **The clash check covers `[[profiles]] shortcut` too** (same message), since a profile on `alt+t` would never fire. | Only `[keys]`: a profile shortcut silently dead. |
| `chord_modifiers` in the Settings dialog | **No entry in stage 1** (a list, like `font.fallbacks`); `hints` gets a Choice entry. The Keyboard page (stage 2) edits chords. `alt_letters`'s switch goes. | A four-way Choice over a list value: a new catalogue kind for one release. |
| The toggle's key repeat | **One toggle per press**: repeats of the toggle chord are dropped, as the palette's are. | Holding Ctrl+Shift+L flips Jetty mode at the repeat rate and floods the server and the file. |
| The pill in a narrow window or one with no workspace | **Shown in every window** (Jetty mode is app-wide), left of the Overview button with 22 px between; drawn only when it fits beside the menus, as the Overview button is. | — |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh jetty-mode-1`. Never commit on `main`. TDD: every new check
  is shown failing once before it is trusted. The gate is `scripts/check.sh`; report counts ("Passed: N, Failed: 0").
  Features first: no perf gates in this plan (check.sh only).
- `jetty-core` stays pure; key routing stays in `jetty-ui`. Nothing blocks the render loop (the save runs on
  `ClientApp::save_client_state`'s thread); no per-frame allocation on the key path: the toggle-only bindings are
  built when the bindings are, and `ChordKeys` is `Copy`.
- v1 is a private release candidate: the new wire messages need no compatibility machinery; `client-state.json`
  takes the new field with `#[serde(default)]`, no version bump.
- Vocabulary: "Jetty mode" (UI, docs, code), never "lock" or "locked". Entry label `Jetty Mode`; pill text
  `Jetty mode`.
- Refused top menu letters: `c`, `d`, `z`. Defaults: `chord_modifiers = ["ctrl", "alt"]`, `hints = "always"`,
  `toggle_jetty_mode = "ctrl+shift+l"`, `menu_mode` unbound. Jetty mode starts on. Lighting delay 150 ms.
- Ctrl+Alt+letter, Ctrl+Shift+letter and Alt+Shift+letter are never menu chords; Shift is ignored on the letters
  after a chord. While an input method shows a preedit, no menu chord and no Alt tap.
- Colours: the spec's hex values are mockup values on the default dark scheme; derive real colours from
  `ChromeColors` and keep text at `MIN_CONTRAST` (4.5) on every fill it is drawn on.
- GUI checks run sandboxed (the owner's live Jetty owns the default socket): separate `XDG_RUNTIME_DIR`,
  `XDG_STATE_HOME`, `XDG_CONFIG_HOME`; screenshots on X11 (`--screenshot` hangs on sandboxed Wayland).
- Conventional Commits scoped by crate (`feat(jetty-ui): …`); stage by path.
- Keep a ledger of rulings (deviation, reason, cost if wrong); at the end write it into this file as
  "## Ledger of rulings" and report it.

## Review Focus

1. **Alt+letter's text** — on Linux, Alt+T can arrive as a press plus `Text("t")`. Expected: the menu opens and no
   `t` reaches the terminal. Test: Task 5, `alt_chord_text_never_reaches_the_terminal`.
2. **Holding the toggle chord** — key repeat. Expected: Jetty mode flips once per press, one `SetJettyMode`, one
   save. Test: Task 4, `holding_the_toggle_flips_once`.
3. **Rebinding the toggle while Jetty mode is off** — a reload sets `toggle_jetty_mode = "f9"`. Expected: F9 turns
   Jetty mode on; the old Ctrl+Shift+L now reaches the terminal. Test: Task 6,
   `a_rebound_toggle_works_while_jetty_mode_is_off`.
4. **Two windows toggle at once** — A sends off, B sends on. Expected: both end on the server's last value. Test:
   Task 3, `every_window_ends_on_the_last_value_the_server_saw`.
5. **Jetty mode turned off from another window while this one holds Ctrl or has a chord menu open** — Expected: the
   lit letters go at once (badges hidden, space kept); the open menu stays until it ends as usual. Tests: Task 8,
   the `title_badge` row "off, held"; Task 6, `an_open_menu_survives_jetty_mode_turning_off_elsewhere`.

---

### Task 1: `[menus]`, `[keys]` and the menu chord clash (jetty-config)

**Files:**
- Modify: `crates/jetty-config/src/schema/settings/sections.rs` (`MenuSettings`, the `Pair` rules),
  `crates/jetty-config/src/schema/keys.rs` (defaults, menu chord check), `crates/jetty-config/src/schema/profiles.rs`
  (only if the profile clash helper is reused), `crates/jetty-config/src/schema/catalogue.rs`,
  `crates/jetty-config/src/lib.rs` (exports), `docs/user/settings.md` (`[menus]` rows: the catalogue tests read it)
- Modify (bridge): `crates/jetty-ui/src/app/menu_mode.rs`, `crates/jetty-ui/src/app/keys.rs` (tests),
  `crates/jetty-ui/src/menus/mode/tests.rs`: every read of `menus.alt_letters` becomes
  `menus.has_chord_modifier(ChordModifier::Alt)`; Task 5 replaces it. Alt+letter now opens menus by default:
  update the jetty-ui tests that relied on `alt_letters` being off by default.
- Test: `crates/jetty-config/src/schema/settings/tests.rs`, `schema/keys.rs` tests, `schema/catalogue/tests.rs`

**Interfaces:**
- Produces:
  - `pub enum ChordModifier { Ctrl, Alt }` (serde lowercase); `pub enum MenuHints { Always, Never }` (serde
    lowercase, `Default` = `Always`).
  - `MenuSettings { pub alt_tap: bool, pub chord_modifiers: Vec<ChordModifier>, pub hints: MenuHints }`, defaults
    `true`, `[Ctrl, Alt]`, `Always`; `alt_letters` removed (an old file's `alt_letters` is an unknown key, reported
    as any is). `impl MenuSettings { pub fn has_chord_modifier(&self, m: ChordModifier) -> bool }`.
  - `pub struct TopMenuLetter { pub name: &'static str, pub title: &'static str, pub letter: char }` and
    `pub const TOP_MENU_LETTERS: [TopMenuLetter; 6]` = file/File/f, edit/Edit/e, pane/Pane/p, tab/Tab/t,
    workspace/Workspace/w, help/Help/h; `pub const REFUSED_TOP_LETTERS: [char; 3] = ['c', 'd', 'z']`.
  - `pub fn menu_chord_menu(chord: &Chord, menus: &MenuSettings) -> Option<&'static TopMenuLetter>`: the top menu a
    chord opens: Ctrl alone or Alt alone (no Shift), that modifier in `chord_modifiers`, key a top letter.
  - `Action::MenuMode` keeps its name and doc; it leaves `default_bindings()`.

- [ ] **Step 1: Write the failing tests**

```rust
// settings/tests.rs
#[test]
fn menus_defaults_and_values() {
    let d = Settings::default();
    assert_eq!(d.menus.chord_modifiers, [ChordModifier::Ctrl, ChordModifier::Alt]);
    assert_eq!(d.menus.hints, MenuHints::Always);
    assert!(d.menus.alt_tap);
    // ["ctrl"], ["alt"], [] and hints = "never" load; "shift" and alt_letters are problems at their line;
    // ["ctrl", "ctrl"] is a problem at chord_modifiers ("lists ctrl twice").
}
#[test]
fn top_menu_letters_are_never_refused_letters() {
    for t in TOP_MENU_LETTERS { assert!(!REFUSED_TOP_LETTERS.contains(&t.letter), "{}", t.name); }
}
// keys.rs tests
#[test]
fn menu_mode_has_no_default_chord() { /* no default binding for Action::MenuMode; ctrl+shift+space is free */ }
#[test]
fn a_key_on_a_menu_chord_is_a_clash() {
    // [keys] open_overview = "alt+t": one problem at open_overview naming the Tab menu.
    // With chord_modifiers = ["ctrl"]: no problem. "alt+shift+t", "ctrl+alt+t", "alt+x": no problem.
}
#[test]
fn a_profile_shortcut_on_a_menu_chord_is_a_clash() { /* profile shortcut "alt+w": problem under that profile */ }
#[test]
fn default_bindings_open_no_menu() { /* no default chord has a menu_chord_menu under the default [menus] */ }
```

Name the state: `settings/tests.rs`'s `write`/`load_strict` helpers (used by the existing `[menus]` test near line
512, which this task rewrites) and `keys.rs`'s `ov`. The clash is a whole-file rule: add `Pair` variants for
(`menus`, `keys`) and (`menus`, `profiles`), with `Tied::Menus`; read how `Pair::Shortcuts` places its problems.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p jetty-config -- menus_ top_menu_letters menu_mode_has a_key_on a_profile_shortcut default_bindings_open`
Expected: FAIL (types and constants not defined; `menu_mode` still bound).

- [ ] **Step 3: Implement**

The problem text, exact: `"{chord} opens the {title} menu (a menu chord); bind another chord, or take {modifier}
out of [menus] chord_modifiers"`, with `chord` as the file spells it, `modifier` `ctrl` or `alt`. The catalogue:
drop `menus.alt_letters`; add `menus.hints`, `Category::Keyboard`, label `"Menu letter hints"`, hint
`Some("Never: letters show only in menus opened from the keyboard")`, `Kind::Choice(&[("always", "Always"),
("never", "Never")])`, `Applies::Now`. `chord_modifiers` gets no entry (a list). `docs/user/settings.md` `[menus]`:
rows for `alt_tap`, `chord_modifiers` (`["ctrl", "alt"]`; `["ctrl"]`, `["alt"]` or `[]`), `hints`; `alt_letters`
gone; mark `chord_modifiers` as edited in the file only, as the doc marks `font.fallbacks`. Update
`default_bindings_match_spec` and the test that rebinds `menu_mode` (it asserts Ctrl+Shift+Space is freed).

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test -p jetty-config && cargo test -p jetty-ui menu`
Expected: PASS, counts named.

- [ ] **Step 5: Commit**

`feat(jetty-config): [menus] chord_modifiers and hints, menu chord clashes, menu_mode unbound`

### Task 2: The built-in letters, set explicitly (jetty-ui)

**Files:**
- Modify: `crates/jetty-ui/src/command/specs.rs` (letters), `crates/jetty-ui/src/menus/layout.rs` (submenu and list
  letters become `char`), `crates/jetty-ui/src/menus/tree.rs` (derivation removed), `crates/jetty-ui/src/menus/bar.rs`,
  `crates/jetty-ui/src/app/menu_mode.rs` (test fixture)
- Test: `crates/jetty-ui/src/menus/tests.rs`, `menus/snapshots/jetty_ui__menus__tests__built_in_letters_are_pinned.snap`

**Interfaces:**
- Consumes: `jetty_config::TOP_MENU_LETTERS` (Task 1).
- Produces: `Entry` has one letter field, `letter: Option<char>`, set by `Entry::letter(self, impl Into<Option<char>>)`
  (replaces `key`); `assign_letters` is gone. `Item::Submenu(&'static str, char, &'static [Item])`; each `List` has a
  fixed letter. `CommandSpec::key` stays `Option<char>` (commands no menu places have none).

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn every_placed_command_has_a_letter() {
    // Walk every MenuId's layout(): each Item::Command/Radio/ActivityPanel id's spec().key is Some.
}
#[test]
fn letters_are_unique_in_every_level() { /* full fixture: in each level (recursively), no letter twice */ }
#[test]
fn top_menu_letters_match_the_config() {
    // TOP_MENUS[i].letter == jetty_config::TOP_MENU_LETTERS[i].letter and titles equal, in order.
}
#[test]
fn letters_do_not_depend_on_the_window() {
    // For WindowFacts::empty(), the full fixture, and the full fixture in WindowMode::Single: every label
    // present in two of them has the same letter in both.
}
```

Then update the snapshot by hand to the "Proposed built-in letters" table (it is the owner-approved content; do not
accept whatever the code prints): only the ten ★ rows of that table change, plus the Edit menu's new last group
(`---`, `j Jetty Mode`) which arrives in Task 4: in this task the snapshot has no Jetty Mode row.

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p jetty-ui -- menus::tests`
Expected: FAIL: `every_placed_command_has_a_letter` (derived entries have `key: None`), the snapshot (ten rows).

- [ ] **Step 3: Implement**

Set `.letter(..)` on every placed spec row per the table; give `Item::Submenu` and each `List` its letter; delete
`assign_letters` and the derivation paragraph of `tree.rs`'s module doc (letters are explicit; the snapshot pins
them). `list_key` stays.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test -p jetty-ui` — Expected: PASS, counts named.

- [ ] **Step 5: Commit**

`feat(jetty-ui): built-in menu letters are explicit and reviewed (Close is c, Select All a, …)`

### Task 3: Jetty mode across windows (jetty-core, jetty-persist, jetty-protocol, jetty-server, jetty-tray, jetty-ui)

**Files:**
- Modify: `crates/jetty-core/src/client_state.rs` (`jetty_mode: bool`, default `true`),
  `crates/jetty-persist/src/client_state.rs` (`#[serde(default = …)]` field, true when absent),
  `crates/jetty-protocol/src/messages/client.rs`, `messages/server.rs`,
  `crates/jetty-server/src/router/connections/published.rs`, `router/connections.rs`, `router.rs`
  (`window_attached`), the empty window's registration (find it: where `AttachTo::Overview` registers a connection),
  `router/observers.rs`, the workspace window's command dispatch (the exhaustive `ClientMsg` match that handles
  `SetPrefs` for a window with a workspace), `crates/jetty-server/src/client.rs` (exhaustive lists),
  `crates/jetty-tray/src/service.rs` (ignores it), `crates/jetty-ui/src/conn/threads.rs` (exhaustive list),
  `crates/jetty-ui/src/app.rs` (field, initial value), `crates/jetty-ui/src/app/session.rs` (handling)
- Test: `crates/jetty-persist` client state tests, `crates/jetty-server/src/router/connections/tests.rs`,
  `crates/jetty-ui/src/app/session_tests.rs`

**Interfaces:**
- Produces:
  - `ClientMsg::SetJettyMode { on: bool }`: "Jetty mode for every window. The server keeps it while it runs and
    sends `JettyMode` to every window, this one included."
  - `ServerMsg::JettyMode { on: bool }`: "Jetty mode, as a window last set it; sent on every change and when a
    window attaches (once one has been set since the server started)."
  - Server: `Published.jetty_mode: Option<bool>`; `Connections::publish_jetty_mode(&mut self, on: bool)` (every
    connection but the tray's); `Connections::give_jetty_mode(&mut self, w: WindowId)` (sends when `Some`).
  - Client: `ClientApp::jetty_mode: bool` (from `client_state.jetty_mode` at start);
    `ClientApp::set_jetty_mode(&mut self, on: bool)`: applies a value (no save, no send); Task 6 adds what it
    refreshes.

- [ ] **Step 1: Write the failing tests**

```rust
// jetty-persist
#[test] fn jetty_mode_round_trips_and_defaults_on() { /* save false → load false; a file without it → true */ }
// jetty-server, RouterHarness (router/test_support.rs: new(config()), attach, from, sent)
#[test]
fn jetty_mode_reaches_every_window_and_later_ones() {
    // windows 1 (workspace) and 2 (AttachTo::Overview), tray 3: 1 sends SetJettyMode{on:false};
    // sent(1) and sent(2) contain JettyMode{on:false}, sent(3) does not. Window 4 attaches: sent(4) has it.
    // Before any SetJettyMode, an attaching window gets no JettyMode.
}
#[test]
fn every_window_ends_on_the_last_value_the_server_saw() {
    // 1 sends off, 2 sends on (same turn): the last JettyMode in sent(1) and sent(2) is on.
}
// jetty-ui, session_tests.rs
#[test] fn a_jetty_mode_message_sets_the_window() { /* ServerMsg::JettyMode{on:false} → app.jetty_mode false */ }
```

- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-persist -p jetty-server -p jetty-ui jetty_mode` —
  Expected: FAIL (variants and field missing).

- [ ] **Step 3: Implement** the variants (weighed by the overhead alone in `queued_size`; queued in order in the
  `Outbox`), the published value and its two calls on attach, the handling from a workspace window and from an
  empty window (the tray's is ignored), and the client's field and message.

- [ ] **Step 4: Run to verify they pass** — `cargo test --workspace` — Expected: PASS, counts named.

- [ ] **Step 5: Commit** — `feat(jetty-server): Jetty mode is app-wide: kept by the server, sent to every window`

### Task 4: The toggle: action, command, Edit menu entry (jetty-config, jetty-ui)

**Files:**
- Modify: `crates/jetty-config/src/schema/keys.rs` (`ToggleJettyMode => "toggle_jetty_mode", "Turn Jetty mode on or
  off: off, every key goes to the program."`, default `ctrl+shift+l`), `crates/jetty-ui/src/command.rs`
  (`Command::ToggleJettyMode`, `WindowFacts::jetty_mode: bool`), `command/specs.rs` (row), `menus/layout.rs`
  (`Item::Check`), the command runner (`ClientApp::run`'s match, `app/commands.rs`), `app/keys.rs` (repeat guard),
  `app/menu_mode.rs` (`window_facts`)
- Modify (the chord is now taken): `docs/user/settings.md:331` and `docs/user/shell-integration.md:139` (profile
  examples on `ctrl+shift+l` → `ctrl+shift+k`), the jetty-config tests that bind `ctrl+shift+l` (keys.rs:641,
  settings/tests.rs:273, 339): move them to a free chord
- Test: `crates/jetty-ui/src/menus/tests.rs` (snapshot), `crates/jetty-ui/src/app/keys.rs` tests

**Interfaces:**
- Consumes: `ClientApp::set_jetty_mode` (Task 3), `ClientApp::save_client_state` (exists).
- Produces: `Command::ToggleJettyMode`; spec row `ToggleJettyMode: "Jetty Mode", Action::ToggleJettyMode,
  |_| Some(Command::ToggleJettyMode) => named("Toggle Jetty Mode"), letter('j')`;
  `Item::Check(CommandId, fn(&WindowFacts<'_>) -> bool)`; Edit's layout ends `Sep, Item::Check(C::ToggleJettyMode,
  |f| f.jetty_mode)`; `ClientApp::toggle_jetty_mode(&mut self)`: flips, `set_jetty_mode`, saves
  (`s.jetty_mode = on`), sends `SetJettyMode { on }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn the_toggle_flips_keeps_and_tells_the_server() {
    let mut app = ClientApp::keyboard_on_1();
    app.frame(vec![press_with(Key::L, Modifiers::CTRL | Modifiers::SHIFT)]);
    assert!(!app.jetty_mode);
    assert!(!app.client_state.jetty_mode, "kept for the save");
    assert!(app.take_sent().contains(&ClientMsg::SetJettyMode { on: false }));
}
#[test]
fn holding_the_toggle_flips_once() {
    // press then three repeats of Ctrl+Shift+L in one frame and the next: jetty_mode false, one SetJettyMode.
}
#[test]
fn the_edit_menu_checks_jetty_mode() { /* Edit's last entry: Check "Jetty Mode", letter j, checked == facts.jetty_mode */ }
```

The snapshot gains `---` and `j Jetty Mode [Ctrl+Shift+L] (checked)` at Edit's end (the fixture's facts have
`jetty_mode: true`; its profile on Ctrl+Shift+L moves to Ctrl+Shift+K).

- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-ui -- the_toggle holding_the_toggle the_edit_menu` —
  Expected: FAIL.

- [ ] **Step 3: Implement.** The repeat guard joins the palette's (`routed.retain` on repeats in `handle_keys`).
  `every_action_has_one_spec` passes with the row.

- [ ] **Step 4: Run to verify they pass** — `cargo test --workspace` — Expected: PASS, counts named.

- [ ] **Step 5: Commit** — `feat(jetty-ui): toggle_jetty_mode (Ctrl+Shift+L) and Edit › Jetty Mode`

### Task 5: Menu chords on Ctrl and Alt (jetty-ui)

**Files:**
- Modify: `crates/jetty-ui/src/menus/mode/events.rs`, `menus/mode.rs` (exports, module doc),
  `app/menu_mode.rs` (`MenuInput` built from settings), `app/overview.rs` and `overview/keys.rs` (the kept Ctrl+F),
  `command.rs` (`WindowFacts::chords`), `command/fixed_keys.rs` and `help.rs` (the "Menu chords" row)
- Test: `crates/jetty-ui/src/menus/mode/tests.rs`, `app/keys.rs` tests, `app/ime_tests.rs`, `help.rs` tests

**Interfaces:**
- Consumes: `jetty_config::{ChordModifier, MenuSettings}` (Task 1).
- Produces:
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] pub struct ChordKeys { pub ctrl: bool, pub alt: bool }`
    with `ChordKeys::NONE` and `ChordKeys::of(&MenuSettings) -> Self`.
  - `pub fn menu_chord(tops: &[TopMenu], chords: ChordKeys, key: Key, mods: Modifiers) -> Option<usize>` (replaces
    `alt_letter_opens`): Ctrl alone with `chords.ctrl`, or Alt alone with `chords.alt` (no Shift, no Mac Command),
    the logical key a top letter.
  - `MenuInput { …, chords: ChordKeys, kept: &[(Key, Modifiers)] }` replaces `alt_letters`.
  - `pub(crate) const OVERVIEW_KEPT: &[(Key, Modifiers)] = &[(Key::F, Modifiers::CTRL)]` in `overview/keys.rs`,
    read by its own Ctrl+F check and passed as `kept` under the Overview (`&[]` over the panes).
  - `WindowFacts::chords: ChordKeys`; `FIXED_KEYS` gains a row, first: what `"Menu chords"`,
    `FixedKeys::Built(menu_chord_keys)`, shown when `facts.chords != ChordKeys::NONE`; text exact:
    `"{Ctrl or Alt|Ctrl|Alt} plus a menu's letter opens it; then the entry's letter"`.

`menu_event`'s order for a press while menu mode is on: repeat (dropped unless an arrow) → the `menu_mode` chord
(leaves) → **Ctrl or Alt held: leave, set `drop_repeats` false, return `None`** (the unit goes on to the shortcuts
and the terminal) → `menu_key`. While off: `drop_repeats` → a `kept` chord returns `None` → `menu_chord` opens.

- [ ] **Step 1: Write the failing tests**

```rust
// menus/mode/tests.rs (pure)
#[test] fn menu_chord_opens_on_ctrl_or_alt_and_a_top_letter() { /* every TOP_MENUS letter, both modifiers */ }
#[test] fn menu_chord_needs_a_configured_modifier() { /* ctrl-only: Alt+T None; alt-only: Ctrl+T None; NONE: None */ }
#[test] fn ctrl_alt_and_shifted_letters_are_never_menu_chords() { /* Ctrl+Alt+T, Ctrl+Shift+T, Alt+Shift+T */ }
#[test] fn ctrl_c_d_z_and_other_letters_open_nothing() { /* Ctrl+C, Ctrl+D, Ctrl+Z, Ctrl+A, Alt+X: None */ }
#[test] fn a_chord_then_a_plain_letter_runs_the_entry() { /* Ctrl+T, release Ctrl, N → Run(NewTab); Shift+N too */ }
#[test] fn a_ctrl_key_in_menu_mode_leaves_and_goes_on() {
    // Ctrl+T then Ctrl+C: second → None, mode Off; a repeat of Ctrl+C after it → None (not dropped).
    // The same from the Alt tap's Bar mode. Ctrl+P, Ctrl+P: the second → None, no menu open.
}
#[test] fn a_held_chord_keeps_its_menu() { /* Ctrl+T then repeat T with Ctrl: Consumed, still Open([3]) */ }
#[test] fn a_kept_chord_is_the_surfaces() { /* kept [(F, CTRL)]: Ctrl+F → None, mode stays Off */ }
// app/keys.rs (ClientApp::keyboard_on_1, frame, take_sent)
#[test] fn alt_chord_text_never_reaches_the_terminal() { /* press Alt+T + Text("t"): Tab open; no Key/Text sent */ }
#[test] fn ctrl_t_then_ctrl_c_sends_ctrl_c() { /* menu closed; a ClientMsg::Key for C with ctrl is sent */ }
// app/ime_tests.rs (its preedit fixture)
#[test] fn no_menu_chord_while_a_preedit_shows() { /* Ctrl+T with a preedit: no menu; the input method has it */ }
// help.rs
#[test] fn the_menu_chord_row_follows_chord_modifiers() { /* ctrl+alt / ctrl / alt texts; absent with none */ }
```

Rewrite `menu_mode_over_the_overview_is_asked_per_key` (`app/keys.rs`): it set `alt_letters`; with defaults,
Ctrl+F still focuses the overlay's search and Alt+E still opens Edit.

- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-ui -- menu_chord a_chord a_ctrl_key a_held a_kept alt_chord ctrl_t_then no_menu_chord the_menu_chord_row` — Expected: FAIL.

- [ ] **Step 3: Implement.** The window builds `MenuInput` with `chords: ChordKeys::of(&settings.menus)` and
  `alt_tap: settings.menus.alt_tap`, both off while `self.ime.showing()` (Task 6 adds Jetty mode). Update
  `menus/mode.rs`'s module doc (chords, no leader default).

- [ ] **Step 4: Run to verify they pass** — `cargo test -p jetty-ui` — Expected: PASS, counts named.

- [ ] **Step 5: Commit** — `feat(jetty-ui): menu chords on Ctrl and Alt; a Ctrl or Alt key in a menu goes to the program`

### Task 6: Jetty mode off gives every key to the program (jetty-ui)

**Files:**
- Modify: `crates/jetty-ui/src/app.rs` (`toggle_only` built with `bindings`, `key_bindings`),
  `app/keys.rs` (route with `key_bindings`), `app/menu_mode.rs` (`MenuInput` from Jetty mode),
  `overview/overlay.rs` (`set_bindings(bindings, jetty_mode)`), `app/overview.rs`, and `set_jetty_mode` (Task 3)
  refreshes the open Overview's bindings
- Test: `crates/jetty-ui/src/app/keys.rs` tests, `crates/jetty-ui/src/overview/overlay_tests.rs`

**Interfaces:**
- Produces: `ClientApp::toggle_only: Vec<(Chord, Action)>` (the `ToggleJettyMode` bindings, rebuilt wherever
  `bindings` is: `app.rs` near `load_bindings`); `fn key_bindings(&self) -> (&[(Chord, Action)], &[(Chord, usize)])`:
  `(bindings, profiles.bindings)` while on, `(toggle_only, &[])` while off. Off: `MenuInput { chords:
  ChordKeys::NONE, alt_tap: false, bindings: key_bindings().0, .. }`. `OverviewState::set_bindings(&mut self,
  bindings: &[(Chord, Action)], jetty_mode: bool)`: exempts `OpenOverview` always, `Paste` only while on.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn jetty_mode_off_sends_shortcuts_to_the_terminal() {
    // jetty_mode false: Ctrl+Shift+T sends a ClientMsg::Key (T, ctrl+shift); no NewTab; F12 and Shift+PageUp too.
}
#[test] fn jetty_mode_off_turns_off_menu_chords_and_the_alt_tap() { /* Ctrl+T, Alt+T sent; an Alt tap: no menu */ }
#[test] fn jetty_mode_off_keeps_the_toggle() { /* Ctrl+Shift+L: jetty_mode true, SetJettyMode{on:true} */ }
#[test] fn a_rebound_toggle_works_while_jetty_mode_is_off() {
    // off; reload settings with [keys] toggle_jetty_mode = "f9" (the reload path settings_view tests use):
    // F9 turns it on; before that, Ctrl+Shift+L is sent to the terminal.
}
#[test] fn jetty_mode_off_leaves_the_search_bar_its_keys() { /* bar open, off: Escape closes it, nothing sent */ }
#[test] fn an_open_menu_survives_jetty_mode_turning_off_elsewhere() {
    // Ctrl+T opens Tab; ServerMsg::JettyMode{on:false} arrives; N still runs New Tab.
}
// overlay_tests.rs (the existing preview-paste test's state)
#[test] fn the_preview_types_the_paste_chord_while_jetty_mode_is_off() { /* no RequestPaste; the key is typed */ }
```

- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-ui -- jetty_mode_off a_rebound an_open_menu the_preview_types` — Expected: FAIL.

- [ ] **Step 3: Implement** as the Interfaces block says. No allocation per frame: `key_bindings` returns slices.

- [ ] **Step 4: Run to verify they pass** — `cargo test -p jetty-ui` — Expected: PASS, counts named.

- [ ] **Step 5: Commit** — `feat(jetty-ui): Jetty mode off gives every key that reaches a terminal to the program`

### Task 7: The menus' darker look and the hint colours (jetty-ui)

**Files:**
- Modify: `crates/jetty-ui/src/chrome.rs` (`ChromeColors` roles, `chrome_colors`, `popup_menu_style_to`)
- Test: `crates/jetty-ui/src/chrome.rs` tests (the every-scheme contrast test near line 535)

**Interfaces:**
- Produces new `ChromeColors` fields:
  - `menu`: drop-downs and context menus: the terminal background moved about 8 % away from the text extreme
    (mockup `#19191c` on a `#1b1c1f` terminal); `menu_hover`: as far from `menu` as `popup_hover` is from `popup`.
    `text`, `dim` and `strong` are guarded on both.
  - `hint_edge`: a faint badge's 1 px outline (no text: `bg` toward `text`, mockup `#3d3e43` on `#212225`).
  - `hint_lit`, `hint_lit_edge`: a lit badge's fill and 1 px border, from the accent the chrome already uses for the
    selection (find it in `chrome_colors`; mockup `#2c3742` and `#7d9bb8`); its letter is `strong`.
  - `pill_on`: the pill's fill when on, a shade off `bg` toward the accent (mockup `#2a3138` on `#212225`); its
    text `text`. Off: no fill, `hint_edge` outline, `dim` text.
- `popup_menu_style_to` fills with `menu`, hovers with `menu_hover`, shadow offset (0, 8), blur 22, black at 70 %,
  and a 1 px window stroke of the text extreme at 4 % alpha.

- [ ] **Step 1: Write the failing tests** — extend the every-scheme contrast test: `text`, `dim`, `strong` ≥
  `MIN_CONTRAST` on `menu` and `menu_hover`; `strong` on `hint_lit`; `text` on `pill_on`; `dim` on `bg` and `menu`
  (a faint letter). New: `menus_sit_further_from_the_text_than_the_bar` (`contrast(menu, text) >= contrast(bg,
  text)` on every scheme); the popup style test asserts the shadow and stroke values.
- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-ui chrome` — Expected: FAIL (fields missing).
- [ ] **Step 3: Implement.** Keep the guard order `chrome_colors` uses; a guarded colour moves, a fill does not.
- [ ] **Step 4: Run to verify they pass** — `cargo test -p jetty-ui` — Expected: PASS, counts named.
- [ ] **Step 5: Commit** — `feat(jetty-ui): darker menus with a deeper shadow, and the hint and pill colours`

### Task 8: The hints: faint letters, lit while held, lit in a keyboard-opened menu (jetty-ui)

**Files:**
- Create: `crates/jetty-ui/src/menus/hints.rs` (pure: the badge table and `HintLight`)
- Modify: `crates/jetty-ui/src/menus/bar.rs` (titles and mouse-opened entries draw badges; `entry_text`'s underline
  and `letter_span` go), `menus/mode_view.rs` (`badged`/`keycap_format` give way to the badge slot; the shortcuts
  dialog's keycaps keep `keycap_format`), `menus.rs`, `app.rs` (`hint_light` field, feeding it each frame, the
  repaint after `wake_in`), the caller of `menu_bar` (pass `HintFacts`)
- Test: `crates/jetty-ui/src/menus/hints.rs` tests, a render test beside `menus/scroll_tests.rs` (or `app/` with
  `test_support::text`)

**Interfaces:**
- Consumes: `ChromeColors` hint roles (Task 7), `jetty_config::MenuHints`, `ChordKeys` (Task 5).
- Produces:
  - `pub enum Badge { None, Space, Faint, Lit }` (`Space`: hidden, its room kept).
  - `#[derive(Clone, Copy)] pub struct HintFacts { pub jetty_mode: bool, pub hints: MenuHints, pub held: bool }`.
  - `pub fn title_badge(f: HintFacts, mode: &MenuBarMode, index: usize) -> Badge`:

    | | `Off` | `Bar` | `Open`, this title | `Open`, another |
    |---|---|---|---|---|
    | `always`, on, not held | Faint | Lit | Lit | Faint |
    | `always`, on, held | Lit | Lit | Lit | Faint |
    | `always`, off (held or not) | Space | Lit | Lit | Faint |
    | `never` (any) | None | Lit | Lit | None |

  - `pub fn entry_badge(f: HintFacts, by_keyboard: bool, enabled: bool) -> Badge`: by keyboard → `Lit` if enabled,
    else `Faint`; by mouse → `None` with `never`, `Space` while off, else `Faint`.
  - `pub const HINT_LIGHT_DELAY: f64 = 0.15;` `#[derive(Default)] pub struct HintLight` with
    `feed(&mut self, ev: &Event, now: f64, chords: ChordKeys)`, `lit(&self, now: f64) -> bool`,
    `wake_in(&self, now: f64) -> Option<f64>`: armed by `ModifiersChanged` to exactly Ctrl (with `chords.ctrl`) or
    exactly Alt (with `chords.alt`); put out by any other modifier set, a key press other than a modifier key, a
    pointer press, `WindowFocused(false)`; once put out by a press, stays out until the modifiers change again.
  - The badge is drawn as its own shapes in a slot before the title or label, the slot as wide as the widest
    letter's keycap (measured once per font size and kept, as `OverviewSizes` keeps its measures); the title's
    galley is the same text in every state. A note keeps the slot's room.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn title_badges_follow_the_table() { /* every cell of the table above */ }
#[test] fn entry_badges_follow_the_table() { /* keyboard enabled/disabled; mouse always/never/off */ }
#[test] fn ctrl_alone_lights_after_the_delay() { /* armed at 0.0: lit(0.14) false, lit(0.15) true, wake_in(0.1)≈0.05 */ }
#[test] fn a_key_while_held_puts_it_out_until_release() { /* Ctrl, C press, still Ctrl at 1.0: not lit; re-arm after release */ }
#[test] fn other_modifiers_and_unconfigured_alt_do_not_light() { /* Ctrl+Shift; Alt with ChordKeys{ctrl:true,alt:false} */ }
#[test] fn focus_loss_and_a_pointer_press_put_it_out() {}
// render (test_support::text gives a galley's rect)
#[test] fn nothing_moves_when_jetty_mode_toggles_or_ctrl_is_held() {
    // The rect of each title galley ("File" … "Help") is equal with Jetty mode on, off, and on with Ctrl held
    // past the delay (FrameIn::at). With hints = never, the titles sit left of where they sit with always.
}
#[test] fn holding_ctrl_asks_for_a_repaint_at_the_delay() { /* a frame with Ctrl pressed asks for one ≤ 0.15 s */ }
```

- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-ui -- hints nothing_moves holding_ctrl` — Expected:
  FAIL (module missing).
- [ ] **Step 3: Implement.** The bar draws one titles loop for every mode (menu mode adds its breadcrumb after the
  titles and its drop-downs, as today). Faint: no fill, `hint_edge` outline, `dim` letter; lit: `hint_lit` fill,
  `hint_lit_edge` border, `strong` letter; uppercase letter, as today's keycaps.
- [ ] **Step 4: Run to verify they pass** — `cargo test -p jetty-ui` — Expected: PASS, counts named.
- [ ] **Step 5: Commit** — `feat(jetty-ui): menu letters always show, faint, and light while Ctrl or Alt is held`

### Task 9: The pill (jetty-ui)

**Files:**
- Create: `crates/jetty-ui/src/menus/pill.rs`
- Modify: `crates/jetty-ui/src/menus/bar.rs` (placed in the right-to-left layout after the Overview button)
- Test: `crates/jetty-ui/src/menus/pill.rs` tests, an app render test (`test_support::{text, button}`)

**Interfaces:**
- Consumes: `ChromeColors::{pill_on, hint_edge, text, dim}` (Task 7), `WindowFacts::{jetty_mode, bindings}`,
  `crate::chords::chord_label`.
- Produces: `pub fn pill_tooltip(on: bool, chord: Option<&str>) -> String` (exact copy below);
  `pub(super) fn jetty_pill(ui: &mut Ui, colors: &ChromeColors, on: bool, tooltip: &str) -> bool` (clicked);
  a click is `MenuPick::Run(Command::ToggleJettyMode)`.
  Tooltip, exact: on: `"Jetty mode is on: Jetty's menu chords and shortcuts work. Click{ or press CHORD} to give
  every key to the program."`; off: `"Jetty mode is off: every key goes to the program. Click{ or press CHORD} to
  turn Jetty's keys back on."` (`{…}` only when the toggle is bound).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn the_tooltip_names_the_chord_when_bound() { /* both states, bound and unbound: the exact texts */ }
#[test] fn the_pill_sits_left_of_the_overview_button() { /* pill.right() + 22 ≈ overview.left() (±1 pt) */ }
#[test] fn clicking_the_pill_toggles_jetty_mode() { /* jetty_mode false; SetJettyMode{on:false} sent */ }
#[test] fn the_pill_shows_in_a_window_with_no_workspace() {}
#[test] fn a_narrow_window_keeps_its_menus_and_drops_the_pill() { /* drawn only when it fits */ }
```

- [ ] **Step 2: Run to verify they fail** — `cargo test -p jetty-ui pill` — Expected: FAIL.
- [ ] **Step 3: Implement.** Text `Jetty mode` in Inter at the bar's size, a rounded pill as tall as the Overview
  button.
- [ ] **Step 4: Run to verify they pass** — `cargo test -p jetty-ui` — Expected: PASS, counts named.
- [ ] **Step 5: Commit** — `feat(jetty-ui): the Jetty mode pill on the menu bar`

### Task 10: The user guides (docs)

**Files:**
- Modify: `docs/user/keyboard.md`, `docs/user/settings.md` (`[keys]`: `toggle_jetty_mode`; `menu_mode` unbound)

- [ ] **Step 1: Rewrite `docs/user/keyboard.md`**: the opening names Jetty mode; a new "## Jetty mode" section
  (on and off, Ctrl+Shift+L, the pill, Edit › Jetty Mode, remembered, every window at once, what stays while off);
  "## Menu mode" becomes "## Menu chords and menu mode" (Ctrl or Alt plus a menu's letter, plain letters after,
  Shift ignored, a Ctrl or Alt key goes to the program, Ctrl+Alt is never a chord (AltGr), Ctrl+C/D/Z always reach
  the program, the Alt tap, `menu_mode` unbound, no chord during a preedit, `chord_modifiers`, `hints`); the
  letters, per menu, as Task 2 pins them; the menu list without a Window menu and with Edit › Jetty Mode; the
  default shortcuts table with `toggle_jetty_mode` and `menu_mode` (unbound); Remapping notes the menu chord clash.
- [ ] **Step 2: Check** every chord and letter in the guide against `default_bindings()` and the snapshot:
  `grep -n "Ctrl+Shift+Space\|alt_letters\|wi\*\*n\*\*dow" docs/user` prints nothing.
- [ ] **Step 3: Commit** — `docs(user): Jetty mode, menu chords and the letters`

### Task 11: Closing

- [ ] **Step 1:** Rebase onto `main` (look for another plan that touched `jetty-ui/src/menus` or `app/keys.rs`),
  rebuild, run `scripts/check.sh`; report its counts.
- [ ] **Step 2:** Sandboxed GUI check on X11 (Global Constraints): screenshots of the bar at rest (faint letters,
  the pill on), Ctrl held 200 ms (lit), Ctrl+T (Tab open, lit entries, dark menu), Jetty mode off (pill off,
  badges hidden, titles unmoved). Compare against the mockups; report differences as rulings.
- [ ] **Step 3:** Write "## Ledger of rulings" into this file; land with `scripts/land.sh`; remove the worktree and
  branch. Retire this plan per `docs/rules/process/specs-and-plans.md` (the spec stays until stage 2 lands).

## Ledger of rulings

Executed 2026-12-13 in `jetty-jetty-mode-1`, subagent-driven, rebased onto `main` at `fece099e` before the close.
Each ruling: what was decided — why — what it costs if wrong.

| # | Ruling | Why | Cost if wrong |
|---|---|---|---|
| R1 | The plan's `app/menu_mode.rs` and `app/commands.rs` are `app/menus.rs` and `app/command.rs`. | The UI structure pass (`b31ca72d`) renamed them after this plan was written. | An implementer edits the wrong file; review catches it. |
| R2 | Task 1's RED was shown by reverting the implementation after writing it. | The tests did fail against the code before it. | A process lapse only. |
| R3 | `docs/user/keyboard.md`'s Ctrl+Shift+Space lines stayed until Task 10. | Task 10 rewrites the guide. | A stale guide between tasks on the branch only. |
| R4 | The two new wire messages bump `PROTO_VERSION` 27 → 28 with a history line. | ADR-0012/0029 bump on every wire change; "no compatibility machinery" means no negotiation, not no bump. | One number, trivially reverted. |
| R5 | Pressing Ctrl, Alt, Shift or Super alone does not end menu mode. | Otherwise pressing Ctrl to start the next chord, or the Alt tap, would end the menu it begins. | One guard in `menu_event`. |
| R6 | Ctrl or Alt plus a letter with a menu open closes it and goes on (never switches menus); Ctrl+Shift+O in menu mode leaves it and opens the Overview. | The owner decision: ends menu mode, goes on as if no menu were open, never opens a menu. | Chaining Ctrl+T, Ctrl+P needs one more press. |
| R7 | With Jetty mode off, the Overview's search box keeps Paste; only the preview types the Paste chord into its terminal. | The search box owns the keyboard (spec). | One list entry. |
| R8 | The toggle works under the Overview (list, search box, preview) in both states, once per press. | Spec: the toggle works in both states, app-wide; the Overview swallowed or typed it. | The Overview cannot use Ctrl+Shift+L itself (it has no use for it). |
| R9 | `MenuInput.bindings` stays the full bindings while Jetty mode is off, overruling Task 6's Interfaces line. | The field is read only while a menu is open, which owns the keyboard (review focus 5); entering menu mode by `menu_mode` is still off via `toggle_only`. | None found. |
| R10 | The `menu`/`menu_hover` text guards stay though no test can fail them. | `menu` sits further from the text than the guarded bar. | A guard that never moves anything. |
| R11 | Mouse-opened check and radio rows draw as menu mode's (✔ beside the shortcut when checked), not egui's checkbox/radio. | Badges line up, and a menu keeps one shape however it was opened. **For the owner to look at.** | Restoring egui's indicators breaks the badge column in those rows. |
| R12 | A faint letter is `dim` at rest and `text` while its title is hovered or open. | `dim` on `hover` measures 4.40–4.47, under `MIN_CONTRAST`. | A faint letter brightens slightly under the pointer. |
| R13 | In menu mode's Bar state the arrow-selected title shows as a selected button. | Every badge is lit there, so the badge cannot mark it. | A different highlight from the old filled keycap. |
| R14 | The light is fed the live chords: none while Jetty mode is off, a preedit shows, or a dialog, the search bar or select mode owns the keyboard. | Letters light only where a chord can fire. | Turning Jetty mode on with Ctrl already down lights nothing until Ctrl is pressed again. |
| R15 | (Overturned by R18.) Focus loss forgot the modifiers and re-armed on return. | — | — |
| R16 | Badge geometry: letter 0.8 × the button font, padding 2 × 1 pt, radius 3, slot at least as wide as tall, 2 pt extra gap. | The mockups bind no px. | A visual tweak. |
| R17 | Each badge allocates a paint closure and a letter `String` per drawn frame; the slot is measured once per font size. | As egui's labels allocate; features first. | Kept galleys per letter in the performance wave (issue filed). |
| R18 | A key press, a pointer press or focus loss puts the light out until Ctrl/Alt is released and pressed again. | The owner decision's wording wins over the brief's "until the modifiers change again". | After Alt+Tab back with Alt held, the user re-presses Alt. |
| R19 | No light while a dialog owns the keyboard. | The chords cannot fire there. | None visible. |
| R20 | Focus loss blocks the light only if Ctrl or Alt is down when focus leaves. | Keeps Alt+Tab out until a release without depending on a platform report on return. | None found. |
| R21 | `jetty_pill` takes a tooltip closure, not `&str`. | The text is built only while the tooltip shows. | None (a signature). |
| R22 | The GUI check ran on a private Xvfb display with XTEST, not the desktop's X11. | No xdotool; XTEST on the desktop could type into the owner's windows. | Lavapipe rendering may differ slightly from the GPU's. |
| R23 | No light and no menu chords while the search bar or select mode owns the keyboard. | R19's reason. | None visible. |
| R24 | The saved Jetty mode follows the server: a window saves a `JettyMode` value that differs from its last saved; the toggle itself does not save. | Two windows, or a quick double toggle, could leave the file on a value other than the server's last. | One save per window per change, all the same value. |
| R25 | Ctrl+F over the Overview's preview opens File, as over a pane; the Overview's list and search box keep Ctrl+F. | Spec anti-goal: a chord that changes with the focused terminal. | Ctrl+F no longer reaches a previewed terminal's program. |
| R26 | A keyboard-opened menu while Jetty mode is off shows the other titles' badges faint (the plan's table). | Transient; plan-mandated. | A brief faint badge. |
| R27 | Two final-fix commits do not build alone (the next commit fixes their imports); history left as is. | Splitting one fix across two fixups for bisect only. | Two non-building commits for a bisect. |

GUI check (R22), at `59f501d6`: the bar at rest (faint letters, the pill on), Ctrl held 3 s (letters lit), Ctrl+T (Tab
open, enabled entries lit, disabled ones faint, no `t` typed), Jetty mode off with Ctrl held (badges hidden, titles
unmoved, the pill outlined and dim, no light), Ctrl+Shift+L while off (back on; `client-state.json` saved), and Ctrl+T
then Alt+X (the menu closes, no `x` typed). Sampled against the mockups: the lit badge's fill `#2d3a41` and edge `#8497ac`
(mockup `#2c3742`, `#7d9bb8`), the faint edge `#3f3f42` (`#3d3e43`); both pill states match. Held Ctrl and Ctrl+T
re-checked at `322b71c4`, after the final fixes. Not checked live: focus returning with no modifier report (Xvfb has no
window manager).
