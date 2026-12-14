# Settings Shortcuts Page Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Settings dialog gains a Shortcuts page that edits `[keys]` (every action, grouped by menu, recorded
from the keyboard, with clashes asked about first), and the Keyboard page gains the Menu shortcut keys row
(`menus.chord_modifiers`), which asks before clearing the shortcuts a tick would turn into menu chords.

**Architecture:**
- **`jetty-config` answers every shortcut question with the loader's own rules.** A new pure module
  `schema/shortcuts.rs` says what giving a chord to an action or a profile would do (free, taken by whom, or refused
  with the loader's message) and which shortcuts a `[menus]` value would make menu chords. It is built on
  `keys::bindings`, `check_bindable`, `profile_bindings`, `menu_chord_menu` and `menu_clash_for`, never a copy of
  them, and its tests use the loader (`parse`) as the oracle. Plan 5 (Profiles editor) reuses it.
- **Writing `[keys]` and a profile's shortcut are `SettingEdit`s.** Each action gets a static dotted key
  (`keys.new_tab`); a `SettingEdit` can name one `[[profiles]]` table by profile name. One Save writes catalogue
  edits, key edits and profile edits in one `edit_text`, which refuses a result the loader rejects (today's rule).
- **`jetty-ui` keeps one draft.** `Draft` (catalogue edits) gains a `ShortcutDraft` (action chords, profiles made
  Automatic), so Save, Cancel's "Discard changes?", and a reload's rebase cover shortcuts with no new path. The
  dialog never holds a clash: a recorded chord that clashes asks first; a reload that makes a kept edit clash drops
  that edit and says so on its row.
- **The recorder takes the press before anything else sees it.** While a chord is recording, the dialog removes the
  frame's key and text events from egui's input before any widget draws, the recorder holds widget focus with Tab,
  arrows and Escape locked to it, and the window sends no clipboard request. Plan 5 reuses the recorder.
- **The window keeps each config error's key.** The dialog reads it to make the Shortcuts page (and the Menu shortcut
  keys row) read-only while `[keys]` or `[[profiles]]` has an error.
- **Not changed:** the loader's rules, the wire, `jetty-core`, what a key press does outside the dialog, the Profiles
  page (plan 5's).

**Tech Stack:** Rust 2024 (the workspace's pinned toolchain); egui/eframe 0.38 (Task 1 confirms); `toml_edit` (already
a `jetty-config` dependency). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md`, section 5 ("Shortcuts page" and
the "Menu shortcut keys" bullet), plus its Goals, Anti-goals and Constraints. The spec is approved; its "My call"
items are settled. **Binding:** `docs/engineering/standards.md` §1.1, §1.3, §2, §3, §4 (the settings catalogue);
ADR-0006 (vocabulary).

**Runs after** plan 3, `docs/superpowers/plans/2026-12-13-settings-small-editors.md` (list rows and saving list
values; landed and retired, its last version is `git show 0f62dbed:<that path>`). Task 1 stops unless it has landed,
then reads what it named. Plans 1 and 2 of the spec may have landed too:
plan 2 removes the Tab menu's Tab Style submenu, which moves `tab_style_wrap` and `tab_style_scroll` to "Other" here.
Every path, name and line below is as of `7a06b293`, and is a claim for Task 1 to check.

## Owner decisions taken by this plan

| Decision | Today / spec | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Where the window keeps a config error's key | `SettingsState::errors: Vec<String>`; `AppOptions::settings_errors: Vec<String>` (`apps/client` maps `ConfigError` to text). The key is lost. | **`SettingsFileError { key: Option<String>, text: String }`**, built `From<&ConfigError>`, held by `SettingsState` and passed in `AppOptions` (the tray's `jetty_tray::SettingsError` keeps the key the same way). | Keep strings and parse the key out of the text: breaks on any message change. Keep a parallel key list: two lists that `save_failed`'s take/set must keep in step. |
| How `[keys]` is written | `SettingEdit::key` is `&'static str`; no edit names an action. | `Action::key_path()` gives `"keys.<name>"` from the `actions!` macro (`concat!`), so edits stay static. A chord equal to the action's default removes its line; None writes `"none"`, unless the default is also unbound (then the line goes). Chords are spelled `ctrl+alt+shift+key`, the order the docs and `chord_keys` use. | Make `SettingEdit::key` a `String`: 63 uses across crates change for one feature. |
| How a profile's shortcut is written | No edit reaches inside `[[profiles]]`. | `SettingEdit` gains `profile: Option<String>`; `SettingEdit::in_profile(name, "profiles.shortcut", value)` sets or removes that key in the `[[profiles]]` table with that `name`, keeping every other byte. Plan 5 extends it to the other keys. | A whole-list rewrite for a one-key change: loses the user's comments, which the spec keeps for an edited profile. |
| The spec's example "Ctrl+T while `new_tab = "ctrl+t"`" | The spec says ticking Ctrl can clash. | **It cannot:** a Ctrl menu chord is a bare Ctrl+letter, which `check_bindable` refuses for `[keys]` and profile shortcuts alike. Only ticking Alt can clash. The question is still built generically from `menu_chord_holders`; a test pins that Ctrl adds no holder. | None: the code is the same either way. |
| An action given a profile's **automatic** Ctrl+Shift+N | Spec: clashes are judged by the loader's rule. | **Not a clash**, as the loader rules (`profile_bindings` skips a taken chord). No question; the Profiles group on the page shows that profile's shortcut change at once. | Ask anyway: the dialog would refuse what the file accepts. |
| ↺ (reset to default) and the dot | Spec: "↺ … shown only on a changed row. A dot marks a changed row". | **↺ shows when the row's chord differs from the action's default; the dot when it differs from the file.** A row the file rebinds can then be reset without recording the default by hand. | ↺ only on rows edited in this dialog: a file rebinding can't be reset from the page. |
| A reload under the dialog that makes a kept edit clash | Spec: a changed row keeps your edit; also "the dialog never holds a clash". | The rebase keeps the edit unless the loader would refuse it against the new file; then it is dropped and its row says `config.toml now gives <chord> to <other>; your change was undone.` The same holds for a kept `menus.chord_modifiers` edit (`config.toml now has shortcuts that would be menu chords; your change was undone.`). | Keep the clash and disable Save: a dialog state the spec forbids. |
| The Menu shortcut keys row while `[keys]` or `[[profiles]]` has an error | Spec covers the Shortcuts and Profiles pages only. | **Read-only too**, with the hint `Not editable while [keys] or [[profiles]] has an error`: its Clear writes `[keys]` and profile shortcuts, from values the file no longer says. | Allow unticking only: a second rule for one row. |
| What a refusal says | Spec: "refused with its message". | The loader's message, verbatim, for the line it would write (`find = "ctrl+t": bare ctrl+letter is reserved for the terminal program`). Recording stays on after a refusal, so the next press tries again. | Dialog-worded messages: a second text to keep in step with the loader's. |
| How a clash names a profile | Spec: "already does <other action>". | `New Tab: <name>`, the Help shortcut list's name for a profile's shortcut. | A new phrase for the same thing. |
| How the search finds the page | Search matches catalogue entries only; the page has none. | `Category::search_terms()` (Shortcuts: `shortcut`, `key`, `binding`). A page found only by its terms shows its heading and one link, `Open the Shortcuts page`, which shows the page and clears the search. If plan 3 added a way to find page-drawn rows, Task 1 rules to use it instead. | List each action in the dialog search: the spec rejects it. |
| Group order | Spec: under the top menu that holds its command, in menu order, then "Other". | `menus::layout::placed_commands(menu)` walks each `TOP_MENUS` layout (submenus included). An action placed nowhere (the menu tests' `PALETTE_ONLY`) goes to "Other" in `Action::ALL` order. | A second table of groups: drifts from the menus. |
| The key a press records | — | Digits by the physical key (as the matcher matches them), every other key by the logical key, through `shortcuts::key_name`. The `=` key records `equals`, literally. Plain Escape cancels, plain Backspace clears; with a modifier each is a chord like any other. | Map `=` to `plus`: `equals` could never be bound. The alias hole this leaves is pre-existing (below). |

**Pre-existing hole, not fixed here:** a press of Ctrl+= fires both a `ctrl+plus` and a `ctrl+equals` binding
(`shortcuts::chord_matches_by` matches `plus` on the `=` key), and the loader does not call the two a clash. Task 1
confirms it; Task 9 files an issue.

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh settings-shortcuts-page` (creates
  `~/Solutions/jetty-settings-shortcuts-page` on `plan/settings-shortcuts-page`). Never commit on `main`; never base
  work on an unlanded branch.
- TDD: show every new test failing once before trusting it. The gate is `scripts/check.sh` (fmt, script tests, clippy
  `-D warnings`, `cargo test --workspace`, `cargo deny check`). Report counts ("Passed: N, Failed: 0"), never "tests
  pass". Every task ends green under the crates it touches (`cargo test -p jetty-config`, `-p jetty-ui`, and
  `-p jetty-client-app` (Task 1 finds the package name) when `apps/client` changes).
- Conventional Commits scoped by crate (`feat(jetty-config): …`, `feat(jetty-ui): …`); stage by path; never
  `git add -A`.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it into this file as `## Ledger of rulings` at the
  end and report it.
- Standards: `jetty-config` stays free of egui; no `unwrap`/`expect` outside tests except documented invariants;
  `thiserror` in libraries; no per-frame allocation added on the frame path when no dialog is open; ADR-0006 words
  (window, workspace, tab, terminal, session; "shortcut" and "chord" as the docs use them).
- `jetty-ui`'s scans pass after every task (`cargo test -p jetty-ui layering`): each new module is named in its
  parent's `//!` list; no `ClientApp` field gains a second writer file.
- UI copy is exact as written here or in the spec. UI rules: roomy, quiet fills, bordered controls, no separator
  lines; nothing moves on a key press (a line that appears under a row on a press is the spec's own design; it must
  not shift the rows above it).
- `docs/user/*.md` and the catalogue's doc ties change in the task that ships the behaviour.
- Closing (Task 9): rebase onto `main`, rebuild, `scripts/check.sh` with counts, `scripts/land.sh`, remove the
  worktree and branch, retire this plan.

## Review Focus

1. **A recorded press that something else also acts on.** Tab moving widget focus, Escape closing the dialog, Enter
   pressing a focused button, Ctrl+V asking for the clipboard, Alt+letter opening a menu. Each must only record.
   *Task 7: one test per key.*
2. **Digits on a shifted or non-US layout.** Ctrl+Shift+1 arrives as a logical `!` (or `&` on AZERTY); recording it
   must give `ctrl+shift+1`, the chord the matcher fires on that key. *Task 5: `read_press` cases.*
3. **The file changes under an open dialog** so that a kept edit now clashes; Save would then fail on a clash the
   dialog let through. *Task 5 (model) and Task 7 (row line).*
4. **The writer stops with a shortcut Save pending and the dialog closed.** `without_save` puts back catalogue keys
   only (`entry(edit.key)`), so `[keys]` and profile shortcuts would keep the unsaved values. *Task 5.*
5. **Hand-written `[keys]` and `[[profiles]]` text.** Comments, an inline `keys = { … }` or dotted `keys.x = …`, and
   the other profiles' text must survive a Save. *Task 3.*

---

## Task 1: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts and
      `cargo test -p jetty-ui -- --list 2>/dev/null | grep -c ': test$'` (and the same for `jetty-config`) in the
      ledger.
- [ ] **Stop unless plan 3 has landed:** `git log --oneline main -- docs/superpowers/plans/2026-12-13-settings-small-editors.md`
      shows it added and either retired (`git log --diff-filter=D --oneline main -- <that path>`) or carrying a
      `## Ledger of rulings`. If not, tell the owner and stop.
- [ ] Read plan 3 (from `git show <sha>:<path>` if retired) and its ledger. Record, with a ruling each where this plan
      must adapt:
      the list value it added to `SettingValue` (this plan calls it `SettingValue::List(Vec<String>)`) and how
      `edit_text` writes it, including whether an empty list removes the key (Task 8 must write `[]`); any new `Kind` and how its control is drawn (`app/settings_dialog/controls.rs`); how a
      page-drawn row is found by the dialog search (if it has a way, Task 6 uses it instead of `search_terms`); how the
      catalogue tests' `doc_value`, `other_value` and `every_documented_key_has_an_entry` handle lists; what it wrote
      in standards §4's catalogue bullet and in `docs/user/settings.md` ("The dialog edits every single-value
      setting…" and the `config.toml` foot notes in `page_note`); any change to `Draft`, `SettingsDialog`,
      `page::pane` or `show_settings`' signature.
- [ ] Check plans 1 and 2: `git log --oneline main -- docs/superpowers/plans/` and `git grep -n '"Tab Style"'
      crates/jetty-ui/src/menus/layout.rs`. Record whether the Tab Style submenu is gone (Task 5's group test then
      lists `TabStyleWrap`/`TabStyleScroll` under Other) and whether `Category` or the Keyboard page changed.
- [ ] Verify this plan's claims, recording each as true or what is there instead:
      - `git grep -n 'pub struct SettingEdit' -A 8 crates/jetty-config/src/schema/edit.rs` (fields `key: &'static
        str`, `value`; `#[non_exhaustive]`, so `jetty-ui` cannot build one by literal);
      - `git grep -n 'non_exhaustive' -A 2 crates/jetty-config/src/schema/keys.rs` (`Chord` is non-exhaustive:
        `jetty-ui` builds chords through `parse_chord`);
      - the Ctrl claim: `cargo test -p jetty-config -- menu_chord` passes and `check_reserved` refuses `ctrl+<letter>`
        (read `keys.rs`); so no valid file holds a Ctrl menu chord;
      - `git grep -n 'InputOwner::Dialog' -A 4 crates/jetty-ui/src/app/keys.rs` (a dialog returns before shortcuts
        and menu chords run, after `forward_clipboard_keys_to_dialog`);
      - `git grep -n 'fn escape_pressed' -A 3 crates/jetty-ui/src/app/dialog_frame.rs` (reads `key_pressed`, which
        counts this frame's events, so removing an event hides it);
      - egui's focus lock: find egui 0.38's way for a focused widget to keep Tab, arrows and Escape
        (`grep -rn 'fn set_focus_lock_filter\|pub struct EventFilter' ~/.cargo/registry/src/*/egui-0.38*/src`),
        and whether the dialog's font draws `↺` (U+21BA); if not, Task 7 paints the icon;
      - `git grep -n '#\[cfg(test)\]' -A 3 crates/jetty-ui/src/menus/layout.rs` (`Item::id` is test-only today);
      - `git grep -n 'const PALETTE_ONLY' -A 25 crates/jetty-ui/src/menus/tests.rs` (the actions Task 5 puts under
        Other);
      - the alias hole above: `git grep -n 'Key::Equals' crates/jetty-ui/src/shortcuts.rs`.
- [ ] Find the names Task 4 needs: the client app's package (`grep -n '^name' apps/client/Cargo.toml`) and every
      `settings_errors`/`set_errors`/`errors()` use
      (`git grep -n 'settings_errors\|set_errors\|take_errors\|settings\.errors()' crates/jetty-ui/src apps/client/src`).
- [ ] Commit nothing; the ledger holds the findings until Task 9 writes it.

## Task 2: The shortcut clash query (`jetty-config`)

**Files:**
- Create: `crates/jetty-config/src/schema/shortcuts.rs` (module doc; tests in-module or `shortcuts/tests.rs` if they
  outweigh it)
- Modify: `crates/jetty-config/src/schema/keys.rs` (`chord_spelling`), `crates/jetty-config/src/schema.rs`,
  `crates/jetty-config/src/lib.rs` (exports)

**Interfaces:**
- Consumes: `keys::{bindings, check_bindable, default_bindings, parse_chord}`, `profiles::{profile_bindings,
  own_profile_bindings, shortcut_chord}` (make `pub(crate)` as needed), `menu_chords::{menu_chord_menu,
  menu_clash_for}`.
- Produces (all `pub`, exported from `jetty_config`):
  - `fn chord_spelling(chord: &Chord) -> String`: the file spelling, modifiers in the order `ctrl`, `alt`, `shift`,
    then the key (`"ctrl+shift+t"`, `"alt+shift+right"`).
  - `enum ShortcutOwner { Action(Action), Profile(usize) }` (`Clone, Copy, Debug, PartialEq, Eq`,
    `#[non_exhaustive]`): an action, or a profile by its place in `Settings::profiles`.
  - `enum ChordCheck { Free, Taken(ShortcutOwner), Refused(String) }` (`Clone, Debug, PartialEq, Eq`,
    `#[non_exhaustive]`).
  - `fn check_chord(s: &Settings, owner: ShortcutOwner, chord: &Chord) -> ChordCheck`: what the loader would make of
    `s` with `owner` given `chord`. `Refused` carries the loader's message for the line that would be written (an
    action: its `[keys]` problem; a profile: its `shortcut` problem; a menu chord: the `MenusKeys`/`MenusProfiles`
    message). `Taken` names the one other owner whose own chord it is (an action's effective binding, or a profile's
    own `shortcut`; a profile's automatic chord is never `Taken`). The owner's own current chord is `Free`. A
    `Profile(i)` past the list is checked as a new profile at the end. `s` is assumed to load clean (the dialog's
    candidate always does).
  - `fn menu_chord_holders(s: &Settings, menus: &MenuSettings) -> Vec<(Chord, ShortcutOwner)>`: every action binding
    and every profile's own shortcut in `s` that `menus` would make a menu chord; actions in `Action::ALL` order,
    then profiles in list order.

- [ ] **Step 1: Write the failing tests** (names and assertions; the fixture is a `config.toml` text the tests parse
      with `crate::schema::settings::parse`, the loader, as the oracle):
  - `chord_spelling_round_trips_through_parse_chord`: for every default chord and `ctrl+alt+shift+f5`, `alt+plus`,
    `shift+pageup`, `f12`: `parse_chord(&chord_spelling(&c)) == Ok(c)`; `chord_spelling(&parse_chord("Shift+CTRL+t")?)
    == "ctrl+shift+t"`; `"alt+shift+right"` spells itself.
  - `check_chord_agrees_with_the_loader`: fixture `[keys] paste_raw = "ctrl+alt+v"`, profiles `Shell` (no shortcut)
    and `Notes` (`shortcut = "ctrl+shift+k"`), default `[menus]`. For every owner (each `Action::ALL`,
    `Profile(0)`, `Profile(1)`) and every chord in: the defaults, `ctrl+alt+v`, `ctrl+shift+k`, `ctrl+shift+1`,
    `ctrl+shift+2`, `alt+t`, `alt+x`, `ctrl+t`, `a`, `shift+a`, `f5`, `shift+pageup`: write the fixture with that
    owner's chord set (a test helper builds the text) and parse it. `Free` ⇔ no error. `Taken(o)` ⇒ errors, and none
    once `o` also gives the chord up (an action `"none"`, a profile's `shortcut` line removed). `Refused(m)` ⇒ an
    error whose `message()` is `m`, whatever else is cleared.
  - `an_action_takes_a_profile_s_automatic_chord_freely`: `check_chord(fixture, Action(Find), ctrl+shift+1) == Free`,
    and after setting it `profile_bindings` gives `Shell` no chord.
  - `a_ctrl_menu_chord_is_refused_as_reserved`: for every `TOP_MENU_LETTERS` letter, `ctrl+<letter>` for
    `Action(NewTab)` is `Refused` with the "bare ctrl+letter is reserved" message (pins the Ctrl decision).
  - `menu_chord_holders_agree_with_the_loader`: base `[menus] chord_modifiers = ["ctrl"]`, `[keys] find = "alt+f"`,
    `Notes` `shortcut = "alt+w"`. Holders for `["ctrl", "alt"]` are `[(alt+f, Action(Find)), (alt+w, Profile(1))]`;
    for `["ctrl"]` and `[]` they are empty. The base with `["ctrl", "alt"]` written loads with errors; with the
    holders also cleared it loads clean.
- [ ] **Step 2:** `cargo test -p jetty-config shortcuts`; expect failures (unresolved names).
- [ ] **Step 3:** Implement the five items above in `schema/shortcuts.rs` and `keys.rs`, calling the loader's
      functions; add nothing that re-states a rule.
- [ ] **Step 4:** `cargo test -p jetty-config`; record the count.
- [ ] **Step 5:** Commit `feat(jetty-config): a shortcut clash query built on the loader's rules`.

## Task 3: Writing `[keys]` and a profile's shortcut (`jetty-config`)

**Files:**
- Modify: `crates/jetty-config/src/schema/keys.rs` (`Action::key_path` in `actions!`, `set_action_chord`,
  `key_edit`), `crates/jetty-config/src/schema/profiles.rs` (`set_profile_shortcut`),
  `crates/jetty-config/src/schema/edit.rs` (`SettingEdit::profile`, `SettingEdit::in_profile`, `apply` for a
  profile edit), `crates/jetty-config/src/lib.rs`

**Interfaces:**
- Consumes: Task 2's `chord_spelling`.
- Produces:
  - `Action::key_path(self) -> &'static str`: `"keys.<name>"`.
  - `fn set_action_chord(keys: &mut KeyOverrides, action: Action, chord: Option<&Chord>)`: the save rule (decisions
    table) on the overrides.
  - `fn key_edit(action: Action, chord: Option<&Chord>) -> SettingEdit`: the file edit of the same rule
    (`value: None` removes the line). Both go through one private function giving the override text or none.
  - `SettingEdit` gains `pub profile: Option<String>`; `SettingEdit::in_profile(profile: &str, key: &'static str,
    value: Option<SettingValue>) -> SettingEdit` (key is `"profiles.<key>"`). `edit_text` applies it to the
    `[[profiles]]` table whose `name` equals `profile`: set or remove the key, keeping decor; no such table (or no
    `[[profiles]]`) is `ConfigError::Edit` naming the profile. The top-level key it touches is `profiles`.
  - `fn set_profile_shortcut(profiles: &mut [Profile], index: usize, chord: Option<&Chord>)`: `None` is Automatic
    (`shortcut` unset).

- [ ] **Step 1: Write the failing tests:**
  - keys.rs `key_path_is_keys_dot_name`: for every action, `a.key_path() == format!("keys.{}", a.name())`.
  - keys.rs `set_action_chord_follows_the_save_rule`: `new_tab` to its default leaves no override; `paste` to None
    writes `"none"`; `paste_raw` (unbound by default) to None leaves no override; `find` to `ctrl+alt+f` writes
    `"ctrl+alt+f"`; each time `bindings(&keys)` gives the asked chord or none.
  - edit.rs `key_edits_load_as_set_action_chord_says`: for the same cases, `edit_text("", &[key_edit(..)])` parsed
    equals `Settings::default()` with `set_action_chord` applied.
  - edit.rs `a_keys_edit_keeps_the_table_s_comments`: text `"[keys]\n# mine\nfind = \"ctrl+shift+k\" # k\n"`, edit
    `copy` to None: the out text still has `# mine` and `find = "ctrl+shift+k" # k` byte for byte, and
    `copy = "none"`.
  - edit.rs `a_keys_edit_into_inline_or_dotted_keys`: `keys = { find = "f5" }` and `keys.find = "f5"` each take a
    `copy` edit; both load with `find` on F5 and `copy` unbound.
  - edit.rs `a_profile_edit_changes_only_that_profile`: two commented profiles; `in_profile("Notes",
    "profiles.shortcut", None)` removes Notes' `shortcut` line only; the rest of the text is unchanged byte for byte.
  - edit.rs `a_profile_edit_for_a_missing_profile_is_refused`: `Err(ConfigError::Edit { .. })` naming `"Nope"`, for
    a file with other profiles and for one with no `[[profiles]]`.
  - edit.rs `freeing_a_profile_s_chord_and_taking_it_is_one_save`: Notes holds `ctrl+shift+k`; `[key_edit(Find,
    ctrl+shift+k), in_profile("Notes", "profiles.shortcut", None)]` is accepted and loads clean; the key edit alone
    is refused (today's rule).
- [ ] **Step 2:** `cargo test -p jetty-config`; expect the new tests to fail.
- [ ] **Step 3:** Implement. Existing `SettingEdit` literals in the crate gain `profile: None`.
- [ ] **Step 4:** `cargo test -p jetty-config`, then `cargo build --workspace --all-targets` (the new field must not
      break another crate's tests); record counts.
- [ ] **Step 5:** Commit `feat(jetty-config): [keys] and profile shortcut edits`.

## Task 4: The window keeps each config error's key (`jetty-ui`, `apps/client`)

**Files:**
- Create: `crates/jetty-ui/src/settings_state/file_error.rs`
- Modify: `crates/jetty-ui/src/settings_state.rs`, `crates/jetty-ui/src/app/options.rs`, `crates/jetty-ui/src/app.rs`
  (`take_startup_errors`, `apply_reload`), `crates/jetty-ui/src/app/notice.rs`,
  `crates/jetty-ui/src/app/settings_dialog/{draw,prompt,save}.rs`, `crates/jetty-ui/src/lib.rs` (re-export),
  `apps/client/src/main.rs`, and the tests Task 1 listed (types only)

**Interfaces:**
- Produces: `pub struct SettingsFileError` (`Clone, Debug, PartialEq, Eq`) with `From<&jetty_config::ConfigError>`,
  `pub fn key(&self) -> Option<&str>`, `pub fn text(&self) -> &str` (the error's `Display`, as the banner shows
  today); `#[cfg(test)] impl From<&str>` (key `None`) for tests; `pub(crate) fn has_error_in(errors:
  &[SettingsFileError], key: &str) -> bool`. `SettingsState::{errors, set_errors, take_errors}` and
  `AppOptions::settings_errors` carry `SettingsFileError`. `show_settings` takes `&[SettingsFileError]`.

- [ ] **Step 1: Write the failing tests** (in `app/settings_dialog/tests.rs`):
  - `a_reload_with_errors_keeps_each_error_s_key`: the state `a_reload_with_errors_applies_the_rest_and_keeps_the_banner`
    builds (a `FileRead::Reload` with `load_error(3, "font", …)` and `load_error(9, "window", …)`); the keys are
    `[Some("font"), Some("window")]` and `has_error_in(errors, "font")`.
  - `an_error_at_start_keeps_its_key`: as `a_file_invalid_at_start_shows_the_banner`, with
    `take_startup_errors(vec![SettingsFileError::from(&load_error(3, "keys", "…"))])`: `has_error_in(.., "keys")`,
    and the banner line is the error's text.
- [ ] **Step 2:** `cargo test -p jetty-ui settings_dialog`; expect compile failures.
- [ ] **Step 3:** Implement. Banner and notice text do not change; existing tests change only their types.
- [ ] **Step 4:** `cargo test -p jetty-ui` and the client app's tests; counts.
- [ ] **Step 5:** Commit `refactor(jetty-ui): the window keeps each config error's key`.

## Task 5: The shortcut models (`jetty-ui`, pure)

**Files:**
- Create: `crates/jetty-ui/src/settings_dialog/shortcuts.rs` (draft, groups, questions),
  `crates/jetty-ui/src/settings_dialog/recorder.rs` (reading a press)
- Modify: `crates/jetty-ui/src/settings_dialog.rs` (modules and docs), `crates/jetty-ui/src/settings_dialog/draft.rs`,
  `crates/jetty-ui/src/menus/layout.rs` (`placed_commands`; `Item::id` no longer test-only),
  `crates/jetty-ui/src/shortcuts.rs` (`key_name` becomes `pub(crate)`), `crates/jetty-ui/src/settings_state/save.rs`
  (`without_save`)

**Interfaces:**
- Consumes: Tasks 2–3 (`check_chord`, `menu_chord_holders`, `set_action_chord`, `key_edit`, `set_profile_shortcut`,
  `SettingEdit::in_profile`, `ShortcutOwner`, `ChordCheck`).
- Produces:
  - `menus::layout::placed_commands(menu: MenuId) -> Vec<CommandId>`: the table commands a bar menu places, in its
    order, submenus included (`ActivityPanel` as `ToggleActivityPanel`).
  - `settings_dialog::shortcuts::ShortcutGroup { title: &'static str, actions: Vec<Action> }` and
    `action_groups() -> Vec<ShortcutGroup>`: `TOP_MENUS` order, then `"Other"`.
  - `ShortcutDraft` (in `shortcuts.rs`): `chord(&self, base: &Settings, a: Action) -> Option<Chord>` (the draft's
    effective chord); `set(&mut self, base: &Settings, a: Action, chord: Option<Chord>)` (the file's own chord
    removes the edit); `make_automatic(&mut self, base: &Settings, profile: usize)`; `is_changed(&self, a: Action) ->
    bool`; `is_dirty(&self) -> bool`; `apply(&self, s: &mut Settings)`; `edits(&self, base: &Settings) ->
    Vec<SettingEdit>` (actions in `Action::ALL` order, then profiles by name).
  - `Draft` gains `shortcuts(&self) -> &ShortcutDraft`, `shortcuts_mut(&mut self) -> &mut ShortcutDraft`,
    `candidate(&self) -> Settings` (the base with every catalogue edit, previewing or not, and the shortcut draft),
    `note(&self, row: NoteRow) -> Option<&str>` with `pub(crate) enum NoteRow { Action(Action), Entry(&'static str)
    }`. `is_dirty` and `edits` include shortcuts (catalogue edits first). `rebase` also rebases the shortcut draft
    (an Automatic edit stays while its profile, matched by name, still has its own shortcut) and then drops, with
    the note copy from the decisions table, each kept edit the loader would refuse against the new base:
    `menus.chord_modifiers` first, then actions in `Action::ALL` order, each checked with `check_chord` /
    `menu_chord_holders` on the candidate without that edit. A row's note clears on its next edit.
  - `enum ShortcutQuestion { Replace { owner: ShortcutOwner, chord: Chord, taken: ShortcutOwner },
    ClearMenuChords { modifiers: SettingValue, holders: Vec<(Chord, ShortcutOwner)> } }`;
    `owner_name(owner: ShortcutOwner, s: &Settings) -> String` (the command's palette name, `spec().name`, or
    `New Tab: <profile name>`); `question_text(q: &ShortcutQuestion, s: &Settings) -> String`:
    `"<Chord> already does <name>. Use it here instead?"`, and for the clear
    `"<Chord>, <Chord> are used by <name>, <name>. Clear them?"` (one holder: `"<Chord> is used by <name>. Clear
    it?"`), chords as `chord_text` shows them.
  - `menu_chord_question(draft: &Draft, wanted: &SettingValue) -> Option<ShortcutQuestion>`: `Some` when the
    candidate with `wanted` as `menus.chord_modifiers` has holders.
  - `settings_dialog::recorder::RecordPress { Chord(Chord), Cancel, Clear, Unnamed }` and `read_press(key: egui::Key,
    physical: Option<egui::Key>, mods: egui::Modifiers) -> RecordPress`.
  - `SettingsState::without_save` also puts back, when no read applied, the base's override of each action a
    `keys.*` edit named, and the base's `shortcut` of each profile an `in_profile` edit named.

- [ ] **Step 1: Write the failing tests:**
  - menus/tests.rs `placed_commands_follow_each_menu`: File's is `[NewWindow, CommandPalette, OpenSettings,
    CloseWindow, QuitAll]` (as Task 1 read the layout); no command is placed in two menus.
  - shortcuts.rs `every_action_is_in_one_group`: titles are `["File", "Edit", "Pane", "Tab", "Workspace", "Help",
    "Other"]`; the groups' actions together are `Action::ALL`, each once; "Other" is the `PALETTE_ONLY` actions (plus
    any Task 1 found moved there) in `Action::ALL` order.
  - shortcuts.rs `setting_the_file_s_chord_removes_the_edit`; `edits_follow_the_save_rule` (`new_tab` to
    `ctrl+alt+t` gives `keys.new_tab = "ctrl+alt+t"`; `paste` to None gives `"none"`; an action the file overrides
    set to its default gives a removal); `make_automatic_is_a_profile_edit` (the `in_profile` removal of Notes'
    shortcut).
  - shortcuts.rs `apply_matches_what_the_file_loads`: for a draft with action edits and an Automatic edit over a
    fixture text, `apply` on the base equals the fixture with `edits` written by `edit_text` and loaded.
  - shortcuts.rs `rebase_keeps_changed_rows_and_follows_the_rest`; `rebase_drops_an_edit_the_new_file_clashes_with`
    (draft `find` to `ctrl+shift+k`; the new base gives Notes `ctrl+shift+k`: the edit is gone and
    `note(NoteRow::Action(Find)) == Some("config.toml now gives Ctrl+Shift+K to New Tab: Notes; your change was
    undone.")`); `rebase_drops_automatic_for_a_profile_gone_or_without_a_shortcut`;
    `rebase_drops_a_modifiers_edit_that_would_make_menu_chords`.
  - draft.rs `a_shortcut_edit_is_dirty_and_saves_after_the_catalogue_edits`.
  - shortcuts.rs `question_texts`: the three copies above, exactly, for one and two holders and a profile owner.
  - recorder.rs `read_press_names_keys_as_the_file_does`: `T`+Ctrl+Shift → `ctrl+shift+t`; logical
    `Exclamationmark`, physical `Num1`, Ctrl+Shift → `ctrl+shift+1`; logical `Minus`, physical `Num6`, Ctrl+Alt →
    `ctrl+alt+6`; `F5` alone → `f5`; `Escape` alone → `Cancel`; `Backspace` alone → `Clear`; Shift+Escape →
    `Chord(shift+escape)`; Ctrl+Backspace → `Chord(ctrl+backspace)`; a key `key_name` cannot name (Ctrl+`Questionmark`)
    → `Unnamed`; `Modifiers { ctrl: true, command: true, .. }` reads as Ctrl alone.
  - settings_state/tests.rs `a_failed_shortcut_save_with_no_read_after_it_puts_back_keys_and_profiles`: the state
    `a_failed_save_with_no_read_after_it_puts_back_only_its_keys` builds, with a held Save of a `keys.find` edit and
    a Notes Automatic edit over a file value that had both changed; `without_save` gives the base's `find` override
    and Notes' shortcut.
- [ ] **Step 2:** `cargo test -p jetty-ui`; expect the new tests to fail.
- [ ] **Step 3:** Implement the items in Interfaces. `Action` has no `Ord`: key the draft by `Action::ALL` position or
      use another container; the order of `edits` is what the tests pin.
- [ ] **Step 4:** `cargo test -p jetty-ui` (count), `cargo test -p jetty-ui layering`.
- [ ] **Step 5:** Commit `feat(jetty-ui): the shortcut draft, groups, questions and press reading`.

## Task 6: The Shortcuts page, listing (`jetty-config`, `jetty-ui`)

**Files:**
- Modify: `crates/jetty-config/src/schema/catalogue.rs` (`Category::Shortcuts`, label `"Shortcuts"`, in `ALL` between
  `Keyboard` and `Profiles`; `Category::search_terms(self) -> &'static [&'static str]`),
  `crates/jetty-config/src/schema/catalogue/tests.rs`
- Create: `crates/jetty-ui/src/app/settings_dialog/shortcuts_page.rs`,
  `crates/jetty-ui/src/app/settings_dialog/tests/shortcuts.rs`
- Modify: `crates/jetty-ui/src/app/settings_dialog/{page,draw}.rs`, `crates/jetty-ui/src/app/settings_dialog.rs`
  (`SettingsDialog` gains the page's state: its filter text), `crates/jetty-ui/src/settings_dialog/search.rs`,
  `docs/user/settings.md`, `docs/user/keyboard.md`

**Interfaces:**
- Consumes: Task 4 (`has_error_in`), Task 5 (`action_groups`, `ShortcutDraft`, `Draft::candidate`, `note`).
- Produces: `search(query)` also returns a category matched only by `search_terms` (with no entries);
  `page::pane` returns whether an edit happened and whether Open config.toml was clicked (Task 7 and 8 rely on it).
- **Requirement.** The page: a filter field (hint `Filter shortcuts`); then per group a heading and one row per
  action: the changed dot (draft differs from file), the action's palette name, its chord as `chord_text` shows it or
  `None`, any `note` under it. Then the `Profiles` group, greyed: each profile's name, its shortcut (own; or
  `Automatic (Ctrl+Shift+N)`; or `Automatic (none free)`), each labelled `set on the Profiles page`, computed from the
  candidate with `profile_bindings`; not clickable. The filter matches the name or the chord text, case-insensitively;
  a group with no match is left out; none at all shows `No shortcuts match.`. While `has_error_in` finds `keys` or
  `profiles`, the rows are disabled and a line above them says `[keys] has an error in config.toml. Fix it there; this
  page is read-only until then.` (`[[profiles]] has an error…`; both: `[keys] and [[profiles]] have errors in
  config.toml. Fix them there; this page is read-only until then.`) with an `Open config.toml` button beside it that
  does what the footer's does. A category found only by its terms shows its heading and the link `Open the Shortcuts
  page`. The Keyboard page's foot note (`Shortcuts are in config.toml under [keys].`) goes.

- [ ] **Step 1: Write the failing tests** (`tests/shortcuts.rs`; state: `dialog_with(fixture, |d| d.category =
      Category::Shortcuts)`, `pane_texts`, `text`, `click`, `big()` from `tests.rs`):
  - `the_page_lists_every_action_under_its_menu`: every group title and every action's palette name is drawn;
    `Ctrl+Shift+T` and `None` (Paste Raw) are drawn; `File` is above `New Window`, which is above `Edit`.
  - `profiles_are_listed_greyed_and_not_editable`: fixture profiles Shell and Notes (`ctrl+shift+k`): `Profiles`,
    `Notes`, `Ctrl+Shift+K`, `Automatic (Ctrl+Shift+1)` and `set on the Profiles page` are drawn; clicking along a
    profile's row leaves the draft clean.
  - `the_filter_matches_names_and_chord_text`: `ctrl+shift+t` shows New Tab only (with its group heading); `split`
    shows Split Right and Split Down; `zzz` shows `No shortcuts match.`.
  - `a_keys_or_profiles_error_makes_the_page_read_only`: errors from a reload as in
    `a_reload_with_errors_applies_the_rest_and_keeps_the_banner`, keyed `keys`, then `profiles`, then both: the line
    for each is drawn in the pane; with a live connection (as `open_config_sends_a_new_tab_launch` builds) the
    page's `Open config.toml` sends the same `Launch`.
  - `the_search_finds_the_shortcuts_page`: for `shortcut`, `key`, `binding`, `Bindings`: the results show a
    `Shortcuts` heading and `Open the Shortcuts page`; clicking it shows the page and empties the query.
  - catalogue/tests.rs: `categories_are_in_order_and_profiles_is_empty` lists `"Shortcuts"` between `"Keyboard"` and
    `"Profiles"` and asserts no entry is in Shortcuts.
- [ ] **Step 2:** `cargo test -p jetty-config catalogue` and `cargo test -p jetty-ui shortcuts`; expect failures.
- [ ] **Step 3:** Implement. `each_category_shows_its_entries` runs over Shortcuts unchanged; if an entry label
      collides with an action name there, rule it in the ledger.
- [ ] **Step 4:** `cargo test -p jetty-config`, `cargo test -p jetty-ui` (counts), `layering`.
- [ ] **Step 5:** Docs: in `docs/user/settings.md` "The Settings dialog", a paragraph on the Shortcuts page (the
      groups, the filter, profiles shown read-only, read-only while `[keys]` or `[[profiles]]` has an error) and
      `[keys]` leaving the file-only list; in `## [keys]`, "Settings > Shortcuts edits it". In
      `docs/user/keyboard.md` "Remapping", one sentence pointing to the page.
- [ ] **Step 6:** Commit `feat(jetty-ui): the Settings dialog's Shortcuts page lists every shortcut`.

## Task 7: Recording, clash questions and reset (`jetty-ui`)

**Files:**
- Create: `crates/jetty-ui/src/app/settings_dialog/recorder.rs`
- Modify: `crates/jetty-ui/src/app/settings_dialog/{shortcuts_page,draw}.rs`,
  `crates/jetty-ui/src/app/settings_dialog.rs` (the recorder and the open question on `SettingsDialog`;
  `is_recording`), `crates/jetty-ui/src/app/keys.rs` (`forward_clipboard_keys_to_dialog`),
  `crates/jetty-ui/src/app/settings_dialog/tests/shortcuts.rs`, `docs/user/settings.md`, `docs/user/keyboard.md`

**Interfaces:**
- Consumes: Task 5 (`read_press`, `ShortcutQuestion`, `question_text`, `ShortcutDraft`), Task 2 (`check_chord`).
- Produces (plan 5 reuses these for a profile's Shortcut field):
  - `ChordRecorder` with `start(&mut self, owner: ShortcutOwner)`, `cancel(&mut self)`, `recording(&self) ->
    Option<ShortcutOwner>`, `take_press(&mut self, ctx: &egui::Context) -> Option<(ShortcutOwner, RecordPress)>`:
    while recording, removes every key, text, copy, cut and paste event from this frame's input and returns the first
    press. `show_settings` calls it before it draws anything.
  - `chord_button(ui: &mut egui::Ui, recorder: &mut ChordRecorder, owner: ShortcutOwner, text: &str, enabled: bool)
    -> egui::Response`: shows `text`, or `Press a key…` while recording `owner`; a click starts recording; while
    recording it holds widget focus with Tab, arrows and Escape locked to it.
  - `question_line(ui: &mut egui::Ui, text: &str, yes: &str, chrome: &ChromeColors) -> Option<bool>` (the yes
    button, or Cancel).
  - `SettingsDialog::is_recording(&self) -> bool`.
- **Requirement.** A press while recording: `Chord` → `check_chord(candidate, owner, chord)`: `Free` sets it and
  ends recording; `Taken` ends recording and shows the Replace question under the row (Replace: the owner gets the
  chord, the other action becomes None, a profile becomes Automatic; Cancel: nothing); `Refused(m)` shows `m` under
  the row and keeps recording. `Clear` sets None and ends; `Cancel` ends with no change; `Unnamed` shows
  `That key can't be a shortcut.` under the row and keeps recording. A click elsewhere, a page switch or the
  search box taking text ends recording. Starting another recording or edit cancels an open question. ↺ shows on a
  row whose draft chord differs from the action's default; it acts as recording the default (a clash asks; a default
  of none sets None). While the page is read-only nothing records and ↺ is hidden. `forward_clipboard_keys_to_dialog`
  sends nothing while the settings dialog is recording.

- [ ] **Step 1: Write the failing tests** (`tests/shortcuts.rs`; state as Task 6; presses from
      `crate::test_events::press_with`; clicks at `text(&out, "<chord>")`):
  - `a_recorded_chord_goes_into_the_draft`: click New Tab's `Ctrl+Shift+T` → `Press a key…` drawn; Ctrl+Alt+T → the
    row shows `Ctrl+Alt+T` with its dot; the draft's edits hold `keys.new_tab = "ctrl+alt+t"`; after a `settle`,
    `take_sent()` holds nothing the press could have sent.
  - `escape_cancels_recording_and_keeps_the_dialog`: recording, Escape: the dialog is open, `confirm_discard` false,
    not recording, draft clean; a second Escape closes it (as `escape_without_changes_closes`).
  - `backspace_sets_none`: Find, Backspace → `None` on the row; edit `keys.find = "none"`.
  - `tab_records_and_never_moves_focus`: Tab alone → the loader's "a key that types needs ctrl or alt" message under
    the row, still recording, and egui's focused widget is not the search box; Ctrl+Tab → `Ctrl+Tab already does Next
    Tab. Use it here instead?`.
  - `enter_while_recording_saves_nothing`: the `enter_commits_nothing` state (`saving_app`): recording, Enter → a
    refusal line; not saving, nothing written.
  - `ctrl_v_while_recording_asks_for_no_paste`: the frame's `viewport_output[ROOT].commands` holds no
    `RequestPaste` (as `overview_tests.rs` reads them); the reserved message shows.
  - `alt_letter_while_recording_opens_no_menu`: Alt+T → the `alt+t opens the Tab menu (a menu chord)…` message, no
    Replace button, `app.mode.menu()` is `None`.
  - `replace_takes_the_chord_from_the_other_action`: New Tab ← Ctrl+Shift+W → the question → Replace: New Tab shows
    `Ctrl+Shift+W`, Close Pane `None`, both dotted. The Cancel variant leaves the draft clean.
  - `replace_makes_a_profile_automatic`: Find ← Ctrl+Shift+K (Notes') → `Ctrl+Shift+K already does New Tab: Notes.
    Use it here instead?` → Replace: Notes shows `Automatic (Ctrl+Shift+2)`; the edits hold Notes' `in_profile`
    removal.
  - `reset_shows_off_default_and_restores_it`: no ↺ on a default row; after a recording, ↺ shows; clicking it
    restores the default and the dot goes. With the default chord moved to another action first, ↺ asks.
  - `nothing_records_while_the_page_is_read_only`: the Task 6 error state; a click on a chord draws no
    `Press a key…`.
  - `switching_page_ends_recording`.
  - `a_saved_shortcut_loads_and_the_window_uses_it`: the `save_writes_the_draft_and_closes_on_ok` state over a
    fixture file; record, Save, `closes`; `read_back` has the override and the profile change; `app.bindings` holds
    the new chord.
  - `a_reload_that_takes_an_edited_chord_undoes_it_on_its_row`: record Find ← Ctrl+Shift+J; reload (`feed_settings`)
    a file giving Notes `ctrl+shift+j`; Find's row shows the note and its file chord.
- [ ] **Step 2:** `cargo test -p jetty-ui shortcuts`; expect failures.
- [ ] **Step 3:** Implement. Use the egui focus lock Task 1 found; if `↺` has no glyph in the dialog font, paint it.
- [ ] **Step 4:** `cargo test -p jetty-ui` (count), `layering`.
- [ ] **Step 5:** Docs: in `docs/user/settings.md`, recording (click a chord, `Press a key…`, Escape cancels,
      Backspace sets None, a refused chord and why, the clash question, ↺, what Save writes: a default removes the
      line, None writes `"none"`; comments in `[keys]` are kept). `docs/user/keyboard.md` "Remapping" names the page's
      recording.
- [ ] **Step 6:** Commit `feat(jetty-ui): record shortcuts in Settings, asking before a clash`.

## Task 8: The Menu shortcut keys row (`jetty-config`, `jetty-ui`)

**Files:**
- Modify: `crates/jetty-config/src/schema/catalogue.rs` (`Kind::Flags`, the entry),
  `crates/jetty-config/src/schema/catalogue/tests.rs`, `crates/jetty-config/src/schema/edit.rs` (only if plan 3
  added no list value), `crates/jetty-ui/src/app/settings_dialog/{controls,page}.rs`,
  `crates/jetty-ui/src/app/settings_dialog/tests/shortcuts.rs`, `docs/user/settings.md` (`[menus]` row and the
  file-only sentence), `docs/user/keyboard.md` ("Settings" under menu chords), `docs/engineering/standards.md` §4

**Interfaces:**
- Consumes: Task 5 (`menu_chord_question`, `question_text`), Task 7 (`question_line`), Task 4 (`has_error_in`).
- Produces: `Kind::Flags(&'static [(&'static str, &'static str)])`: any of a fixed set, each `(file value, display
  name)`, held as the list value with the picked values in that slice's order (`[]` for none). The entry: key
  `menus.chord_modifiers`, category Keyboard (after `menus.hints`), label `Menu shortcut keys`, hint `Ctrl or Alt with
  a menu's letter opens it; neither turns them off`, kind `Flags(&[("ctrl", "Ctrl"), ("alt", "Alt")])`, applies
  `Now`, previews `false`.
- **Requirement.** The control is one checkbox per flag. A change for which `menu_chord_question` gives `Some` does not
  reach the draft: the row shows the question (`question_line`, yes is `Clear`); Clear sets the modifiers and, for
  each holder, the action to None or the profile to Automatic; Cancel changes nothing. Unticking never asks. While
  `has_error_in` finds `keys` or `profiles`, both boxes are disabled and the hint reads `Not editable while [keys] or
  [[profiles]] has an error`. The dialog search finds the row as any entry. An empty `Flags` value writes
  `chord_modifiers = []` (chords off): if plan 3's `Entry::edit` removes the key for an empty list, `Flags` is
  excepted, since removal would mean the default, Ctrl and Alt.

- [ ] **Step 1: Write the failing tests:**
  - catalogue/tests.rs: the existing ties now cover the entry (`defaults_match_settings_default` reads
    `["ctrl", "alt"]` from the doc row; `write_then_read_round_trips` and `edits_keep_the_rest_of_the_file` gain a
    `Flags` case in `other_value`); `every_documented_key_has_an_entry` loses `menus.chord_modifiers` from its
    exclusions, and its comment for `keys` says the Shortcuts page edits it. New `flags_load_in_set_order`: each of
    `[]`, `["ctrl"]`, `["alt"]`, `["ctrl", "alt"]` written through `entry.edit` loads to the same
    `chord_modifiers`.
  - `ticking_alt_over_an_alt_letter_binding_asks_first`: base `[menus] chord_modifiers = ["ctrl"]`, `[keys] find =
    "alt+f"`, Notes `shortcut = "alt+w"`: tick Alt → `Alt+F, Alt+W are used by Find, New Tab: Notes. Clear them?`;
    Cancel: draft clean, Alt unticked; Clear: the draft holds `["ctrl", "alt"]`, Find `None`, Notes Automatic.
  - `unticking_never_asks`: untick Ctrl → no question, the draft holds `["alt"]`.
  - `the_row_is_read_only_while_keys_or_profiles_has_an_error`: the Task 6 error state; clicking a box changes
    nothing and the hint is drawn.
  - `a_saved_clear_loads`: the `saving_app` state over that base file; tick, Clear, Save, `closes`; `read_back` has
    `chord_modifiers = ["ctrl", "alt"]`, `find = "none"`, no Notes `shortcut`, and loads with no error.
- [ ] **Step 2:** `cargo test -p jetty-config catalogue` and `cargo test -p jetty-ui shortcuts`; expect failures.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p jetty-config`, `cargo test -p jetty-ui` (counts), `layering`.
- [ ] **Step 5:** Docs: the `[menus]` table's `chord_modifiers` row drops "edited in the file only" and names the
      row; `docs/user/settings.md`'s file-only sentence no longer lists `[keys]` or `menus.chord_modifiers` (only what
      plan 5 has not yet shipped stays); `docs/user/keyboard.md` "Settings" names the row and its question. Standards
      §4's catalogue bullet (as plan 3 left it) says `[keys]` is edited on the Shortcuts page, and that
      `menus.chord_modifiers` asks before clearing shortcuts through the clash query, the one per-key rule in the
      dialog.
- [ ] **Step 6:** Commit `feat(jetty-ui): the Menu shortcut keys row asks before clearing shortcuts`.

## Task 9: Closing

- [ ] Rebase onto `main` (`git -C ~/Solutions/jetty-settings-shortcuts-page rebase main`), looking first for plans that
      touched the same files (`git log --oneline HEAD..main -- crates/jetty-config/src/schema crates/jetty-ui/src/app/settings_dialog
      crates/jetty-ui/src/settings_dialog docs/user docs/engineering/standards.md`). Rebuild and re-run
      `scripts/check.sh`; record "Passed: N, Failed: 0" for scripts and cargo, and the `jetty-ui` and `jetty-config`
      test counts against Task 1's.
- [ ] File the issues (preview the text with the owner first; plain sentence titles): the Ctrl+= alias hole (Task 1's
      finding, with the two chords and `chord_matches_by`), and any item the ledger deferred.
- [ ] Write `## Ledger of rulings` into this file and commit it (`docs(plans): …`).
- [ ] Land: `scripts/land.sh` from the worktree; record the sha from `land: LANDED <sha> on main`; check it with
      `git merge-base --is-ancestor <sha> main`.
- [ ] Retire this plan in the same session (`docs/rules/process/specs-and-plans.md`, "Retiring"): walk it section by
      section; what shipped goes to its homes (`docs/user/settings.md`, `docs/user/keyboard.md`, standards §4, the
      `jetty_config::schema::shortcuts` and `settings_dialog::shortcuts` module docs); each claim about the future
      becomes an issue; bring the owner the boundaries this plan set without a ruling (the decisions table) once;
      de-link (`git grep -n 2026-12-13-settings-shortcuts-page`); delete the file; name its last sha in the retiring
      commit; land that commit with `scripts/land.sh`. **Do not retire the spec** unless all five of its plans have
      landed (`git log --oneline main -- docs/superpowers/plans/`); plan 5 normally runs after this one and retires
      it.
- [ ] Remove the worktree and branch: `git -C ~/Solutions/jetty worktree remove ~/Solutions/jetty-settings-shortcuts-page`,
      then `git -C ~/Solutions/jetty branch -d plan/settings-shortcuts-page` (no `--force`).

## Ledger of rulings

Executed 2026-12-13 in `plan/settings-shortcuts-page` from `c7d14488`, subagent-driven, one review per task and a final
whole-branch review. Plans 1, 2 and 3 had landed. Each line: the ruling, why, and what it costs if wrong.

**Pre-flight (Task 1).** Every claim the plan names held, except as ruled below. The list value is
`SettingValue::List(Vec<String>)`, and an empty one writes `key = []`, so Task 8 needed no exception. The Ctrl claim
holds (`menu_chord` tests: 4 passed, 0 failed). The Tab Style submenu is gone, so `TabStyleWrap` and `TabStyleScroll`
are under Other. Inter has U+21BA. The client package is `jetty-client-app`. The Ctrl+= alias hole is confirmed
(`shortcuts.rs`, `chord_matches_by`). Baseline gate: cargo Passed 5661, Failed 0; `--list` counts: jetty-ui 1680,
jetty-config 212.

- R1: Task 6 uses `Category::search_terms()`. Plan 3 left no way to find a page-drawn row (`search.rs` matches entries
  only). Cost: a later unification of page search.
- R2: standards §4's catalogue bullet was amended in Task 6, which ships the hand-drawn page, not Task 8. Docs change in
  the task that ships the behaviour. Cost: none.
- R3: the window sends no clipboard request while a chord records, because `forward_clipboard_keys_to_dialog` checks
  `is_recording()`. That function reads the window's own events, which input removal cannot reach. Cost: none.
- R4: the recorder requests focus and a repaint when it starts, and re-asserts egui's focus lock filter every frame. The
  filter needs focus in the last frame and in this one. Cost: a Tab in the very frame after the click could move
  focus.
- R5: ↺ is a text glyph (Inter has it). Cost: none.
- R6: a refusal shows the loader's `message()` verbatim, prefix included (`key binding: find = "ctrl+t": …`); the
  decisions table quoted it without the prefix. A menu-chord refusal has no prefix, so the two shapes differ. Cost: a
  prefix strip in the UI later.
- R7 (revised in Task 5): a reload's rebase starts each pass from the new base with every changed action unbound. It
  checks the kept edits in order (`menus.chord_modifiers` first, then actions in `Action::ALL` order) and restarts
  after a drop. "The candidate without that edit" (the plan's text) can still hold other clashing edits and fail to
  load clean. Checking against "base plus edits kept so far" would wrongly drop a swap. Cost: extra passes, at most one
  per edit.
- R8: a kept action edit that the new file makes a menu chord is dropped with `config.toml now makes <Chord> a menu
  chord; your change was undone.` (no copy in the plan). Cost: one string.
- R9: the page filter matches a chord key by key. Every key but the last matches whole. The last may be partly typed,
  and if it is a whole key name it also matches a modifier's start. Both the page's spelling (`PgUp`) and the file's
  (`pageup`) match, and a row with no chord matches what it shows. The plan's own test (`ctrl+shift+t` shows New Tab
  only) rules out a substring match. Cost: a few extra matches.
- R10: the settings sidebar scrolls (a ninth category passed the dialog's size cap at 600×400). The Shortcuts page pins
  its title, read-only line and filter above its own scroll area. Cost: a layout tweak.
- R11: `each_category_shows_its_entries` exempts profile names on Shortcuts too, because the built-in profile "Shell"
  equals the Shell entry's label. Cost: none (test only).
- R12: while any dialog is open, the activity output ignores Escape and copy. It read them before the dialog could
  take them. Cost: Ctrl+C with a dialog open no longer copies an output selection behind it.
- R13: the Menu shortcut keys rule lives in `app/settings_dialog/menu_keys.rs` and reuses the page's one open question.
  Cost: a module move.
- R14: ↺ has the hover text `Reset to default`, the spec's own words for it. Cost: one string.
- R15: two layout tests from main's contrast pass pick the rightmost scroll track. The sidebar scrolls (R10) and main's
  bars show at rest, so at 1600×400 the first track found was the sidebar's. Cost: none (test only).
- Task 2: `check_chord` checks a `Profile(i)` past the list as a new, unnamed profile, so its refusal reads
  `profile "": …`. Plan 5 may pass the new profile's name. `held_chords` debug-asserts a clean load.
- Task 3: inline `profiles = [{…}]` takes a profile edit (the loader accepts the form). The writer's delayed `save`
  keeps one edit per profile, where it used to keep one per key. Shortcut edits go only through `save_now` (one
  `edit_text`), which the dialog's Save uses. `is_pending` still answers per key. `jetty_config::PROFILE_SHORTCUT_KEY`
  is the one spelling of `profiles.shortcut`.
- Task 6: search terms match per word, as a prefix either way, so "keyboard" also finds Shortcuts. A profile list that
  does not resolve shows `Automatic (none free)` (only while read-only). A reload note is drawn in the error colour.
- Task 7: `ChordRecorder::end_frame` ends a recording whose row was not drawn this frame: a page switch, the search, the
  filter, or read-only. `take_press` also removes paste-image, middle-click-paste and IME events. A repeat press
  records nothing. Replace checks the chord again when clicked. An open question closes when the draft's revision
  changes (any edit, a reload, a page switch, read-only). Escape closes it first. An invisible sizing pass keeps a
  recording alive.
- Task 8: the Menu shortcut keys entry reads in the flag set's order whatever the file's order, and a test ties the set
  to every `ChordModifier`. Space on a focused checkbox can open the question, as a click does.

**Closing.** Rebased onto `main` (the UI contrast pass among it), then `scripts/check.sh`: cargo Passed 5876,
Failed 0; script tests Passed 236, Failed 0; deny ok. `--list` counts: jetty-ui 1859 (from 1680), jetty-config 239
(from 212). Issues (the Ctrl+= alias hole, and a click in a dialog clearing an activity output's selection) wait on
the owner's preview.

**Left to the owner** (boundaries set without a ruling of theirs):
- A shortcut edit made before `[keys]` or `[[profiles]]` gets a file error stays in the draft behind the read-only page,
  and Save is refused until the file is fixed or the change is discarded.
- `set on the Profiles page` (the spec's copy) is transitional until plan 5 makes that page edit profiles.
- The refusal's two shapes (R6).
