# Settings Dialog Follow-ups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none left open. #578 takes the owner's triage recommendation (D8) and widens it by one rule, stated
in the table: every pair of chords one key press fires is one chord. A config that binds `ctrl+plus` and
`ctrl+equals` loaded before and now reports a `[keys]` clash. That is the behaviour D8 asked for.

**Goal:** The settings dialog's code repeats less (#586). `parse_profile_cwd` has a typed error (#585). A refused
environment variable marks its own row (#587). A field's error clears when another edit makes it valid (#589). A
locked reload keeps a profile's page open (#590). A reload during a pending Save keeps the saved values (#462).
`ctrl+plus` and `ctrl+equals` are one chord (#578). The bounded #276 items are done, segments get a focus mark (#571),
and the config watcher's dropped-watcher branch is tested (#603).

**Architecture:**
- jetty-config:
  - The TOML table helpers move to `schema/toml_table.rs`; `profiles/write.rs` no longer imports from `edit.rs`.
  - `ProfileCwdError` replaces `parse_profile_cwd`'s `String`.
  - `ProfileProblem` carries the env variable a problem is placed at.
  - `Chord::fires_on` / `Chord::same_press` hold the one plus/equals rule. The UI matcher uses the first; every clash
    check uses the second.
  - The emoji entry reads its default as empty.
  - The watcher's burst-end step becomes a function a test can drive.
- jetty-ui:
  - The three row looks share `app/settings_dialog/row_look.rs`.
  - The two shortcut press paths share `recorder/offer.rs`.
  - `EnvRows` marks rows by the loader's placement.
  - `ProfileFields::recheck` runs when the draft's revision moves.
  - A locked reload reopens the page by the file's name.
  - `SettingsState::reload` holds a pending Save's keys once its dialog closed.
  - A focused text field takes the first Escape.
  - Segments and flag boxes are added left to right, and a focused segment has an edge.

**Tech Stack:** Rust 1.100, edition 2024; egui 0.38, toml_edit, notify (all already dependencies). No new dependency.

**Spec:** the issues, paraphrased:
- #586:
  1. `schema/profiles/write.rs` and `schema/edit.rs` import each other.
  2. `profile_page/rows.rs` is a third copy of the dot-and-label row (beside `page::row` and `shortcut_row`).
  3. `profile_page/shortcut.rs`'s `on_press`/`offer`/`replace` mirror `shortcuts_page.rs`'s; only the step that
     gives the chord differs. Share them, with that step as a closure.
- #585: `parse_profile_cwd -> Result<ProfileCwd, String>` (`schema/profiles.rs:40`) should be a `thiserror` type whose
  `Display` is today's text.
- #587: `EnvRows::revalidate` finds bad rows by searching the message for `"<name>"` (`profile_fields.rs:234`). A long
  name, a name with a NUL, or an unrelated message quoting the same text marks the wrong row or none.
- #589: a field refused by the loader keeps its message until its own text changes, even when another edit makes it
  valid (Shell typed `Notes`; rename Notes to Work; Shell still refused). Re-check problem fields when the draft's
  revision moves.
- #590: a reload with an error in `[keys]`, `[[profiles]]` or `[menus]` gives the rows new ids, so an open profile's
  page closes. Reopen the file's profile of the same name.
- #462: `save_now` (`io/settings_file.rs:178`) marks nothing pending. A reload landing while a Save is pending may
  show the file's older values for the saved keys. Done when a test shows whether it does, and it is fixed if so.
- #578: `chord_matches_by` (`jetty-ui/src/shortcuts.rs:89-93`) fires a `plus` chord on `=`. So `font_bigger =
  ctrl+plus` and `find = ctrl+equals` both fire on Ctrl+=, the loader sees no clash, and the recorder can make the
  pair.
- #276: Escape in the search box or a number closes the dialog. Tab visits a segmented control right to left. The
  emoji font's empty choice says "System default" and shows a false dot. Test gaps: the sidebar dimming during a
  search, clearing the search, the "%" display, the search cache, and the font-list fill.
- #571: a focused segment looks unfocused (`controls.rs:328` sets every state's `bg_stroke` to none).
- #603: `watch.rs:162`'s `ControlFlow::Break` on a dropped watcher is untested. It needs a seam for the receiver.

**Already done (close or trim at landing):**
- #276: the sidebar scrolls (`app/settings_dialog/draw.rs:211-214`). `draw.rs` is split (292 lines;
  `controls.rs`, `numbers.rs`, `drop_down.rs` and `editors.rs` exist). A missing `$EDITOR` falls back to a shell with
  a short message (`settings_dialog/open_config.rs:17-31`). A tab choice made just before opening is pinned by
  `a_dialog_opened_while_a_tab_choice_is_pending_shows_that_choice` (`app/settings_dialog/tests.rs:225`). The profile
  shortcut text is pinned by `shortcut_texts_follow_place_and_actions` (`settings_dialog/profiles/tests.rs:189`).
- #276, "Discard while a Save is pending can still write": obsolete. Cancel or Escape on the dialog whose Save is
  pending now closes it with no prompt, and the Save applies by design (`app/settings_dialog.rs:269-280`, pinned by
  `a_save_reply_after_the_dialog_closed_still_applies`). A newer dialog's Discard leaves an earlier Save in flight, by
  the same design.
- #586 item 1's aside: `file_names` already takes `&DocumentMut` (`schema/profiles/write.rs:200`).

**Binding:** `docs/engineering/standards.md` §1.3, §1.4, §2, §3; ADR-0006 (vocabulary), ADR-0058 (colour roles).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #578: which chords clash | Equal chords only. | Two chords with the same Ctrl and Alt clash when one key press fires both: `ctrl+plus` ≡ `ctrl+equals` ≡ `ctrl+shift+equals`, `ctrl+plus` ≡ `ctrl+shift+plus`, `ctrl+shift+plus` ≡ `ctrl+shift+equals`. The rule is derived from the matcher's own (`Chord::fires_on`, moved to jetty-config), so the two cannot drift. Messages unchanged; `docs/user/keyboard.md` says such chords are the same chord. | D8 alone (plus vs unshifted equals): Ctrl+Plus still fires `ctrl+plus` and `ctrl+shift+plus` together. Not matching plus on `=`: US users lose Ctrl+= for a bigger font. |
| #587: how a row is found | Message text search. | `ProfileProblem` gains `env_name: Option<String>`, read from the loader's placement (`env.<name>`). The rows named by a problem of this profile are marked. The issue suggests re-checking each row with the loader's rules; this way copies no rule (`profile_check.rs:1-2`). | A per-row copy of the env rules in jetty-ui drifts from the loader's. |
| #589: when and what re-checks | Never. | When the draft's revision differs from the last check, and the draft is not locked: every profile text and env block that holds a problem, in list order, then Name, Icon, Command, Folder, env. A now-valid one reaches the draft before the next is checked. Catalogue fields are left out: their check is against an empty file (`catalogue.rs:241-245`), so no other edit can change it. | Every frame: a loader check per problem field per frame. A check of every field: costs more and changes nothing. |
| #590: which page reopens | None (back to the list). | The page of the row whose `was` name is the closed page's `was` name. A row added in the dialog has none, so the list shows, with its note. | The current name: an added "Work" could open the file's unrelated "Work". |
| #462: the fix | The window holds 5 menu keys while pending (`settings_state.rs:65-82`). | Test first. If older values show, then while a Save is pending and its dialog closed with the preview kept, a reload keeps each of the Save's keys at the window's value (`put_back` from the kept values). A writer that stops then puts the Save's keys back from the last read, not the base. `save_now` and the port are unchanged. | The issue's "`save_now` marks keys pending": `hold_pending` reads only the 5 menu keys, so it would show nothing, and every port adapter's contract would change. |
| #276: Escape | Escape always closes (or asks). | A text field focused at the frame's start (`ctx.text_edit_focused()`, true for a number being typed) takes Escape. The search box also clears its text, a typed number is abandoned (egui's own), and any other field just loses focus. The next Escape is the dialog's. A recording row and an open drop-down keep their rules. | Only the search and numbers: a profile's Name field would still close the dialog on its first Escape. |
| #276: the emoji row | Empty choice "System default"; picking it shows a dot. | `Kind::Font` gains `empty: Option<&'static str>`, the font an empty value stands for. The emoji entry's `empty` is the default font's name, its `read` gives `""` for that name, and its drop-down shows that name as the empty choice and leaves it out of the list. No dot, one row. | Relabelling only: the false dot stays, and the default shows twice. |
| #571 and #276: Tab order and focus mark | Choices added right to left. No focus look on a selected segment. | Segments and flag boxes go in an inner left-to-right layout. The control's place is unchanged. A focused segment draws an inside `EDGE_W` edge, `accent_text` on the selected one and `accent` on the others: the primary button's rule (`dialog_frame.rs:47-53`). | egui's outline: drawn outside the segment, it overlaps the trough's border. |
| #586: where shared code lives | Copies. | `schema/toml_table.rs` holds `set_toml_in` and `remove_in`. `profile_tables` moves into `write.rs`, its only user. `PROFILES` moves into `profiles.rs`. `app/settings_dialog/row_look.rs` holds the dot and label columns. `app/settings_dialog/recorder/offer.rs` holds `on_press` and `replace` with a `give` closure. | Leaving `PROFILES` in `edit.rs` keeps a `write → edit` import. |
| #603: the seam | The closure inside `watch_with`. | `fn burst_end(...) -> ControlFlow<()>`, generic over `DirWatch`, so a test runs `burst::run` with burst's `Script` and a dead `Weak`. The issue's "capture the body through `spawn`" owns the real receiver, whose sender notify drops on its own thread later, so it is not deterministic. | A sleep in the test, or none. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh settings-dialog` (`~/Solutions/jetty-settings-dialog`, branch
  `plan/settings-dialog`), then `cd` there or use absolute paths. Never use the EnterWorktree tool: it stops for a
  permission prompt. Never commit on `main`.
- **Never touch `~/Solutions/jetty-settings-followups`** (another session's uncommitted start on #585).
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate
  takes up to an hour on this shared machine. Between commits inside a task, run the touched crates' tests, clippy,
  fmt and doc. Run the full gate at each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-config`, `jetty-ui`, `docs`, `plans`), staged by path, each carrying
  `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests. Nothing new runs per frame while no dialog
  is open, and nothing blocks the render loop. `cargo test -p jetty-ui layering` passes: each new module is named in
  its parent's `//!` list.
- A test file over ~400 lines is not added to: Task 1 splits first, and new tests go to the files this plan names.
  `app/settings_dialog/tests/shortcuts.rs` is not split (the drag-select plan cites its line 850).
- Shared files, edited append-only: `crates/jetty-config/src/lib.rs` and `schema.rs` (re-exports),
  `crates/jetty-ui/src/app/headless.rs` (one body), `docs/user/keyboard.md` (the `[keys]` rules list; drag-select
  edits another section).
- **Untouched:** `git diff main...HEAD -- crates/jetty-protocol crates/jetty-platform crates/jetty-server
  crates/jetty-core apps tools crates/jetty-config/src/schema/links.rs crates/jetty-ui/src/conn
  crates/jetty-ui/src/app/connection.rs crates/jetty-ui/src/app/pointer.rs crates/jetty-ui/src/pointer
  crates/jetty-ui/src/app/activity crates/jetty-ui/src/app/link_worker crates/jetty-ui/src/app/link_worker.rs` prints
  nothing at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into this file as "## Ledger of rulings" at
  the end.

## Review Focus

1. **A re-check that applies changes the revision.** The next frame checks again. It must settle, not flip between
   two texts. Task 6's `competing_texts_settle_in_list_order` pins it.
2. **A Save that fails after a held reload.** The window must end on the file as read after the failure, not on held
   values. A stopped writer must end on the last read. Task 8 keeps both existing #337 and #451 tests green, and adds
   the held case.
3. **A config that loaded before #578.** `ctrl+plus` plus `ctrl+equals` now gives a `[keys]` error at start, and
   that table keeps its earlier bindings (the defaults). Task 9 pins the message, and the user doc says so.
4. **Escape and focus.** A recording row still takes Escape first, an open question still closes, and an open
   drop-down still wins. Task 10's tests cover each. The existing tests that press Escape with a field focused are
   updated with a ruling, one each.
5. **A renamed profile's page across a locked reload.** It reopens on the file's name, read-only. Task 7 pins it.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts and these in the
      ledger: `cargo test -p jetty-config --lib`, `cargo test -p jetty-ui --lib settings_dialog`,
      `cargo test -p jetty-ui --lib settings_state`, `cargo test -p jetty-ui --lib shortcuts`.
- [ ] #585: `git log --oneline main -S ProfileCwdError -- crates/jetty-config` and
      `git log --oneline main..plan/settings-followups`. If `ProfileCwdError` is on `main`, drop Task 4 with a ruling.
      Otherwise Task 4 runs here, and the final report tells the owner to discard that worktree and branch.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-config crates/jetty-ui/src/settings_dialog
      crates/jetty-ui/src/app/settings_dialog crates/jetty-ui/src/app/settings_dialog.rs
      crates/jetty-ui/src/settings_state.rs crates/jetty-ui/src/settings_state crates/jetty-ui/src/shortcuts.rs
      docs/user/keyboard.md docs/user/settings.md`. Read each diff, and adjust tasks with a ruling.
- [ ] Re-locate with `grep -n` and record: `message.contains` (`profile_fields.rs`); `fn parse_profile_cwd`;
      `parse_profile_cwd(text)?`; `profile_tables`, `set_toml_in`, `remove_in`, `PROFILES` (`schema/`);
      `KeyMatch::Logical if`; `o == c` (`keys.rs`); `*c == chord` (`profiles.rs`); `held == chord` (`shortcuts.rs`);
      `.rev()` and `bg_stroke = Stroke::NONE` (`controls.rs`); `SYSTEM_DEFAULT`; `let held = hold_pending`;
      `fn keep_preview`; `weak.upgrade`; `let escape =` (`draw.rs`); `d.forget_gone_rows()`.
- [ ] `wc -l` every file named below. Record the sizes.

## Task 1: Test files split before they grow (pure moves, jetty-ui)

- **Files:**
  - `app/settings_dialog/tests/profiles.rs` (1323 lines) keeps its doc, constants and every helper, made
    `pub(super)`. Then `mod list; mod reload; mod page; mod shortcut;`.
    - `profiles/list.rs`: `the_list_shows_each_profile_in_order` through `a_sidebar_pick_leaves_the_profile_s_page`,
      plus `the_search_finds_the_profiles_page` and `built_ins_show_and_one_edit_writes_them_all`.
    - `profiles/reload.rs`: `a_profiles_error_makes_the_list_read_only` through
      `a_reload_that_undoes_the_open_profile_s_edit_says_so_on_its_page`.
    - `profiles/page.rs`: `the_page_shows_every_field` through
      `a_profile_s_page_is_read_only_while_profiles_are_locked`.
    - `profiles/shortcut.rs`: `recording_a_free_chord_sets_the_shortcut` to the end.
  - `tests/save_after_close.rs` (551): `edited_file` through
    `a_stopped_writer_rebases_a_newer_dialog_onto_what_it_puts_back` move to `save_after_close/reload.rs`.
  - `settings_dialog/profile_fields/tests.rs` (336): `env_state` through `a_name_with_nul_or_equals_is_refused` move to
    `profile_fields/tests/env.rs`.
- **Requirement:** names and assertions unchanged; only `mod`, `use` and visibility change. Every file ends under 400
  lines. Test counts per module path are equal before and after.
- [ ] Move, count, run the untouched check, `scripts/check.sh`. Commit
      `refactor(jetty-ui): the settings dialog's long test files split by topic` (`Refs #586`).

## Task 2: The profile writer and the edit share a table module (jetty-config, #586 item 1)

- **Files:** create `crates/jetty-config/src/schema/toml_table.rs`. Modify `schema.rs` (one `mod` line),
  `schema/edit.rs`, `schema/profiles.rs` and `schema/profiles/write.rs`.
- **Requirement:**
  - `set_toml_in` and `remove_in` move unchanged to `toml_table.rs` (`pub(in crate::schema)`).
  - `profile_tables` moves into `write.rs` (private).
  - `PROFILES` moves into `profiles.rs` (`pub(in crate::schema)`).
  - `edit.rs` keeps `set_in` and imports the rest.
  - Module docs follow the move.
- **Check:** `grep -n 'schema::edit' crates/jetty-config/src/schema/profiles.rs
  crates/jetty-config/src/schema/profiles/write.rs` prints nothing. `cargo test -p jetty-config --lib` count is equal.
- [ ] Move, check, `scripts/check.sh`. Commit
      `refactor(jetty-config): the profile writer no longer imports the edit; both use toml_table` (`Refs #586`).

## Task 3: One row look and one press path in the settings dialog (jetty-ui, #586 items 2-3)

- **Files:**
  - Create `app/settings_dialog/row_look.rs` and `app/settings_dialog/recorder/offer.rs`.
  - Modify `app/settings_dialog.rs` (`mod row_look;` and the `//!` list), `recorder.rs` (`mod offer;` and its doc),
    `page.rs` (`row`), `profile_page/rows.rs`, `shortcuts_page.rs` (`shortcut_row`, `on_press`, `offer`, `replace`),
    `profile_page/shortcut.rs` (`on_press`, `offer`, `replace`), `tests/look.rs`.
- **Interfaces:**
  - `row_look.rs`:
    - `DOT_W`, `DOT_R`, `ROW_GAP` and `DOT_GAP` (the 6 pt after the dot), moved from `page.rs` and
      `shortcuts_page.rs`;
    - `pub(super) fn changed_dot(ui: &mut Ui, line_h: f32, dot: bool, chrome: &ChromeColors)`;
    - `pub(super) fn label_column<R>(ui: &mut Ui, width: f32, lines: impl FnOnce(&mut Ui) -> R) -> R`;
    - `pub(super) fn under_label<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R`, the `DOT_W + DOT_GAP` indent.
    - Each page keeps its own column widths and row pads.
  - `offer.rs`, with `type Give<'a> = &'a mut dyn FnMut(&mut SettingsDialog, Option<&Chord>, &[ShortcutOwner]) -> bool`
    (or a generic):
    - `pub(in crate::app::settings_dialog) fn on_press(d, owner: ShortcutOwner, press: RecordPress, give) -> bool`;
    - `pub(in crate::app::settings_dialog) fn replace(d, q: &ShortcutQuestion, give) -> bool`.
    - Behaviour as today on both pages: Clear closes the question and recording, then `give(None, &[])`. Free cancels
      and gives. Taken asks. Refused refuses. Unnamed refuses with `UNNAMED`. Cancel cancels.
    - The Shortcuts page's `give` is `set_shortcut_freeing(a, chord.cloned(), holders)` (true). The profile page's is
      today's `give`.
    - The Shortcuts page keeps its early return for a profile owner (cancel, `false`), because profile rows are not
      editable there.
- **Tests:**
  - `tests/look.rs`, `every_page_puts_the_dot_and_the_label_in_one_place`. State: `ClientApp::for_test()` and `open`,
    shown on Appearance, on Shortcuts (`category`) and on Shell's page (`profile_page = id_at(0)`). For each, a row's
    label left minus its page title's left (`Font size` and `Appearance`; the first action's name and `Shortcuts`;
    `Name` and `‹ Profiles`) is `DOT_W + DOT_GAP`. Break: `shortcut_row`'s item spacing 8.
  - The press refactor is guarded by the existing tests. Break: `offer.rs`'s Free arm leaves recording on. Both
    `profiles/shortcut.rs::recording_a_free_chord_sets_the_shortcut` and
    `tests/shortcuts.rs::a_recorded_chord_goes_into_the_draft` fail.
- [ ] Red (the look test passes today; show its break), refactor, breaks, `scripts/check.sh`. Commit
      `refactor(jetty-ui): the settings pages share one row look and one shortcut press path` (`Refs #586`).

## Task 4: `parse_profile_cwd` gives a typed error (jetty-config + call site, #585)

Skip with a ruling if Task 0 found `ProfileCwdError` on `main`.
- **Files:** `schema/profiles.rs`, `schema.rs` and `lib.rs` (re-export), `schema/settings/profile_check.rs` (tests),
  `jetty-ui/src/settings_dialog/profile_fields.rs:68`.
- **Interfaces:** `#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)] #[non_exhaustive] pub struct
  ProfileCwdError { pub text: String }`, whose `Display` is today's text byte for byte. `parse_profile_cwd(&str) ->
  Result<ProfileCwd, ProfileCwdError>`. The deserializer keeps `map_err(serde::de::Error::custom)`, and
  `profile_fields.rs` maps it with `to_string()`.
- **Tests:** `parse_profile_cwd_is_the_loader_s_rule` asserts, for `relative/dir`, `""` and `~user`:
  - `Err(ProfileCwdError { text })`;
  - its `to_string()` inside the loader's message.

  Adversarial: a `text` with a quote and a newline is escaped the same in `Display` as in the loader. Break: the
  `Display` drops the `{text:?}`.
- [ ] Red (does not compile), implement, break, `scripts/check.sh`. Commit
      `refactor(jetty-config): parse_profile_cwd returns ProfileCwdError` (`Refs #585`).

## Task 5: A refused variable marks its own row (jetty-config + jetty-ui, #587)

- **Files:** `schema/settings/profile_check.rs`, `jetty-ui/src/settings_dialog/profile_fields.rs`
  (`revalidate`), `profile_fields/tests/env.rs`.
- **Interfaces:** `ProfileProblem::env_name: Option<String>` is the key below `env` in the problem's path (`[Index(i),
  Key("env"), Key(name), ..]`), else `None`. `revalidate` marks every row whose name is the `env_name` of a problem
  with `index == Some(i)`. The message stays the first problem's.
- **Tests:**
  - `profile_check.rs`, `an_env_problem_names_its_variable`: a value over `MAX_PROFILE_TEXT` under a 100-char name
    gives that name. A duplicate profile name gives `None`.
  - `env.rs`, `a_refused_variable_marks_its_own_row`, state from `env_state()`. Each of these marks exactly its row,
    and today none:
    - a 5000-byte name;
    - a name `"A\0B"`;
    - a 5000-byte value under a 100-char name.
  - Adversarial: `s` with two profiles named `A` (built directly), then a variable `A` added to profile 0 → the
    message shows and no row is marked (today the `A` row is).
  - Break: restore the `message.contains` search.
- [ ] Red, implement, break, `scripts/check.sh`. Commits:
      - `feat(jetty-config): a profile problem names the env variable it is about` (`Refs #587`);
      - `fix(jetty-ui): a refused environment variable marks its own row` (`Refs #587`).

## Task 6: A field's error clears when another edit makes it valid (jetty-ui, #589)

- **Files:** `settings_dialog/field_text.rs`, `profile_fields.rs`, `draft.rs` (a lock accessor),
  `app/settings_dialog.rs`, `app/settings_dialog/draw.rs` (one call), `profile_fields/tests/recheck.rs`,
  `app/settings_dialog/tests/profiles/recheck.rs`.
  - `app/settings_dialog.rs` is 401 lines. Move `forget_gone_rows`, `field_problem` and this task's method into a
    child `app/settings_dialog/profile_rows.rs` (an `impl SettingsDialog` block, named in the `//!` list).
- **Interfaces:**
  - `FieldText::recheck(&mut self, parse) -> Option<SettingValue>`: `None` and no change without a problem. Otherwise
    it is `edit` of its own text, so a still-refused text gets the newer message.
  - `ProfileFields::recheck(&mut self, s: &mut Settings, order: &[(RowId, usize)]) -> Vec<(RowId, Profile)>`. The
    order is in the decision table. Each accepted text or env map is written into `s` before the next check. It
    returns each acceptance in order.
  - `Draft::lock(&self) -> Option<LockedBy>`.
  - `SettingsDialog::recheck_profile_fields(&mut self) -> bool`. It does nothing when the revision equals
    `fields_checked_at` or the draft is locked. Otherwise it applies each acceptance with `set_profile`, then stores the
    revision after them. It returns whether the draft changed. `show_settings` calls it before drawing (`changed |=`).
- **Tests:**
  - `recheck.rs` (pure), state from `state()` and `first_id()`:
    - `a_refused_name_passes_once_the_other_is_renamed`: Shell's Name `Notes` is refused; rename Notes to Work in `s`;
      `recheck` gives Shell named `Notes`, and the field has no problem.
    - `competing_texts_settle_in_list_order`: rows 0 and 1 both typed `Z` while row 2 is `Z`; rename row 2. Row 0
      passes. Row 1 stays refused with `duplicate profile name "Z"`. A second `recheck` gives nothing.
    - Also: a still-refused text gets the new message; an env row with a problem passes the same way; nothing changes
      without a problem.
  - App, `profiles/recheck.rs`, state from `page.rs`'s `a_duplicate_name_is_refused_and_moves_nothing`:
    - Rename Notes through `set_profile`, then one frame: no message; `profile(app, 0).name == "Notes"`;
      `field_problem()` is `None`.
    - Adversarial: under a lock (`load_error` on `keys`, as `reload.rs` builds it), nothing is applied.
  - Break: `recheck_profile_fields` returns at once.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `fix(jetty-ui): a profile field's error clears when another edit makes it valid` (`Refs #589`).

## Task 7: A locked reload keeps a profile's page open (jetty-ui, #590)

- **Files:** `app/settings_dialog/profile_rows.rs`, `app/settings_dialog.rs` (`on_settings_loaded`'s closure),
  `tests/profiles/reload.rs`.
- **Interfaces:** `SettingsDialog::rebase(&mut self, base: Settings, locked: Option<LockedBy>)` does three things:
  - takes the open page's `was` name (`profiles().was(id)`);
  - calls `draft.rebase` and `forget_gone_rows`;
  - if the page closed, opens the row whose `was` name it is.

  `on_settings_loaded` calls it.
- **Tests (`reload.rs`):** `a_locked_reload_keeps_the_open_profile_s_page`, state from
  `a_profiles_error_makes_the_list_read_only`:
  - Notes's page open, a profile added, a reload with a `keys` error → `‹ Profiles` and `Notes` drawn, read-only line
    shown.
  - Notes renamed `Work` on its page → the page shows `Notes`.
  - Adversarial: an added profile's page → the list.
  - `a_reload_that_removes_the_open_profile_returns_to_the_list` still passes.
  - Break: drop the reopen.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `fix(jetty-ui): a locked reload keeps the open profile's page` (`Refs #590`).

## Task 8: A reload while a Save is pending keeps the saved values (jetty-ui, #462)

- **Files:** `settings_state.rs` (`reload`, `keep_preview`), `settings_state/save.rs`,
  `app/settings_dialog/tests/save_after_close/reload.rs`.
- [ ] **Test first (the Done-when):** `a_reload_read_before_the_save_shows_the_saved_values`. State from
      `a_failed_save_after_the_dialog_closed_keeps_a_reload_applied_meanwhile`: `SAVED_SCHEME` previewed,
      `pending_save`, `cancel_saving`, `reload_file(edited_file())`, one `settings_frame`.
      - Expect `colors.name() == SAVED_SCHEME` and `tab_style() == Scroll`.
      - Run it. If it passes, the window never showed older values: record the ruling, keep the test, close #462 with
        it, and skip the fix.
      - Expected today: `crisp-dark`.
- **Interfaces (if it fails):**
  - `PendingSave` gains `kept: bool` (set by `keep_preview`) and `last_read: Option<Settings>`, the unheld file of
    the last reload. `last_read` replaces `read_applied`.
  - `reload`: when `kept`, each of the Save's edits is `put_back(&mut held, &self.file, edit)` after
    `hold_pending`.
  - `without_save`: put back from `last_read`, else from `base`.
- **Tests (adversarial):**
  - Then `tx.send(written(...))` → the window shows the written file.
  - With the dialog still open and saving, a reload is not held: the draft's base takes the reload's values.
  - The #337 and #451 tests (`save_after_close/reload.rs`) pass unchanged. The #451 test's file is `edited_file()`
    exactly.
  - Break: `without_save` ignores `last_read` (the #451 test fails).
- [ ] Implement, breaks, `scripts/check.sh`. Commit
      `fix(jetty-ui): a reload read before a pending Save keeps the saved values` (`Refs #462`).

## Task 9: One key press, one chord (jetty-config + jetty-ui, #578)

- **Files:** create `crates/jetty-config/src/schema/keys/press.rs` (with its tests); `keys.rs` (`mod press;`, the
  clash at `o == c`); `profiles.rs` (`*c == chord` at :140, :156, :332, :381); `shortcuts.rs` (`held == chord`);
  `jetty-ui/src/shortcuts.rs` (the `Logical` arms); `docs/user/keyboard.md`.
- **Interfaces:**
  - `impl Chord { pub fn fires_on(&self, key: &str, shift: bool) -> bool }`: the logical rule moved from
    `chord_matches_by`. A `plus` chord fires on `plus` with any Shift, and on `equals` when it has no Shift or Shift
    is held. Any other chord fires on its own key with its own Shift.
  - `pub fn same_press(&self, other: &Chord) -> bool`: Ctrl and Alt equal, and some `(key, shift)` with `key` one of
    the two chords' keys fires both.
  - `chord_matches_by`'s Logical arms become one call: `key_name(key).is_some_and(|k| chord.fires_on(k, mods.shift))`.
- **Tests (`press.rs`):**
  - `same_press_is_one_key_press`, table-driven:
    - true: `ctrl+plus`/`ctrl+equals`; `ctrl+plus`/`ctrl+shift+equals`; `ctrl+plus`/`ctrl+shift+plus`;
      `ctrl+shift+plus`/`ctrl+shift+equals`; equal chords.
    - false: `ctrl+shift+plus`/`ctrl+equals`; `alt+plus`/`ctrl+plus`; `ctrl+equals`/`ctrl+shift+equals`;
      `ctrl+1`/`ctrl+shift+1`.
    - Symmetric for every pair.
  - `the_loader_refuses_plus_and_equals_together`:
    - `bindings` with `find = "ctrl+equals"` → `Err`, `"… are bound to the same chord"`;
    - a profile `shortcut = "ctrl+equals"` → its clash problem with `font_bigger`;
    - `check_chord(&Settings::default(), Action(Find), ctrl+equals) == Taken(Action(FontBigger))`;
    - adversarial: `font_bigger = "ctrl+equals"` alone loads.
  - The existing `jetty-ui` `shortcuts::` tests pass unchanged (the matcher's behaviour is the same).
  - Break: `same_press` is `==`.
- [ ] `docs/user/keyboard.md`, after "Two actions … cannot share a chord": "`plus` also names the `=` key, so
      `ctrl+plus`, `ctrl+equals`, `ctrl+shift+equals` and `ctrl+shift+plus` are one key press: two of them in one file
      clash."
- [ ] Red, implement, break, `scripts/check.sh`. Commits:
      - `feat(jetty-config): chords one key press fires are one chord` (`Refs #578`);
      - `refactor(jetty-ui): the shortcut matcher takes the plus rule from jetty-config` (`Refs #578`).

## Task 10: The bounded #276 items and the segment focus mark (jetty-ui + one jetty-config entry, #276, #571)

- **Files:**
  - `app/settings_dialog/draw.rs` (Escape, the search box);
  - `controls.rs` (`segmented`, `flags_value`, the emoji drop-down), plus a new `controls/tests.rs`;
  - `jetty-config/src/schema/catalogue.rs` (`Kind::Font`, the emoji entry), `drop_down.rs` (`names` leaves `empty`'s
    name out of `list`);
  - `app/render_changes.rs` and `app/headless.rs` (the font-list fill);
  - `tests/keys.rs` and `tests/search.rs` (new);
  - `docs/user/settings.md`.
- **Interfaces:**
  - `Kind::Font { monospace: bool, empty: Option<&'static str> }`.
  - `ClientApp::give_font_families(&mut self, fonts: FontFamilies) -> bool`: true when a settings dialog is open and
    took them. `apply_render_changes` and `headless_font_families` call it.
- **Tests:**
  - `controls/tests.rs` (a bare `egui::Context` running `segmented` in a `right_to_left` layout, as `page::row` does;
    `chrome_colors(&Settings::default().colors)`):
    - `segments_take_the_focus_left_to_right`: Tab, Space picks the first choice; Tab, Space the second. Today the
      first Tab lands on the last.
    - `flags_take_the_focus_left_to_right`, for `flags_value`, the same way.
    - `a_focused_segment_has_an_edge`: the selected segment focused has an inside stroke in `accent_text`; an
      unselected one focused has one in `accent`; none unfocused; segment rects equal in both frames. Break: no
      stroke.
  - `tests/keys.rs`:
    - `escape_in_the_search_clears_it_and_keeps_the_dialog`: click the search box, type `tab`, Escape → `query` is
      empty and the dialog is open. A second Escape closes it.
    - `escape_while_typing_a_number_abandons_it`: on `Scrollback`, type `5`, Escape → the draft is unchanged and
      the dialog is open.
    - Adversarial:
      - Escape with no field focused closes as before;
      - a recording row's Escape stops recording only (`escape_cancels_recording_and_keeps_the_dialog`, unchanged);
      - an open drop-down's Escape closes the drop-down only.
    - Then run `grep -rn 'Key::Escape' crates/jetty-ui/src/app/settings_dialog/tests*`. Each test that now fails
      because a field had the focus gets one more Escape, with a ruling naming it. Expected:
      `profiles/page.rs::a_duplicate_name_is_refused_and_moves_nothing`, `tests/editors.rs::closing_with_an_invalid_text_asks_first`.
  - `tests/search.rs`:
    - `the_sidebar_dims_categories_without_a_match`: query `tab`. Pills with no match are drawn in
      `dim.gamma_multiply(0.55)`, and none is filled.
    - `clearing_the_search_returns_to_the_selected_category`.
    - `the_search_is_recomputed_only_when_the_query_changes` (`results()` twice gives the same buffer, then a new query
      gives new results).
    - `a_percent_entry_shows_percent`: `Background opacity` shows `100%`, and `90%` after the draft's value is 0.9.
    - `the_emoji_row_names_its_default_and_shows_no_dot`: the drop-down shows `Noto Color Emoji`. Picking the empty
      choice leaves `is_dirty()` false and no dot. The list has the name once. A Save writes no `emoji_font`.
    - `font_families_reach_only_an_open_dialog`: `give_font_families` is false with no dialog, true with one.
  - `docs/user/settings.md:38` and `:123`: Escape first leaves a text field (the search box clears), then closes.
- [ ] Red, implement, the breaks named above, `scripts/check.sh`. Commits:
      - `fix(jetty-ui): Escape in a settings text field leaves the field before the dialog` (`Refs #276`);
      - `fix(jetty-ui): segmented choices and flags take the focus left to right; a focused segment shows it`
        (`Refs #276 #571`);
      - `fix(jetty-config): the emoji font's empty choice names the font and is no change` (`Refs #276`);
      - `test(jetty-ui): the settings search, percent display and font list fill` (`Refs #276`).

## Task 11: The watcher's dropped-watcher branch is tested (jetty-config, #603)

- **Files:** `io/watch.rs`, `io/watch/tests.rs`, `io/watch/burst.rs` (`#[cfg(test)] pub(super) mod tests;`),
  `io/watch/burst/tests.rs` (`Script` becomes `pub(in crate::io::watch)`), `io/watch/target/tests.rs` (`Dirs`, the
  same).
- **Interfaces:** `fn burst_end<W: DirWatch>(weak: &Weak<Mutex<W>>, target: &mut Target, path: &Path, dir: &Path,
  target_name: &Mutex<Option<OsString>>, on_change: &mut impl FnMut()) -> ControlFlow<()>`. The spawned body calls it
  inside `burst::run`, with the same behaviour.
- **Tests (`watch/tests.rs`):**
  - `a_watcher_dropped_mid_burst_gives_no_reload`: `Script` `[Event, Quiet, Event, Quiet]`, `Weak::<Mutex<Dirs>>::new()`
    (`Dirs` from `target/tests.rs`, made `pub(in crate::io::watch)`). Expect:
    - no `on_change`;
    - `asks == [None, Some(DEBOUNCE)]`;
    - two entries left.
  - Adversarial: a live `Arc<Mutex<Dirs>>` and `[Event, Quiet, Closed]` → one `on_change`.
  - Break: the dead-weak arm continues; the asks run on and the script runs out.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `test(jetty-config): a watcher dropped mid-burst gives no reload` (`Refs #603`).

## Task 12: Close the plan

- [ ] **Follow-ups.** Do what the work turns up, if it needs no owner ruling and takes half a day or less: items in
      these issues, work in the files this plan changed, and what the reviews found there. Land them with this plan.
      Each one that waits gets an issue filed and recommended. Candidates:
      - `control()` (`controls.rs`, ~92 lines) reviewed for a split;
      - any `==` chord comparison Task 9's grep missed in jetty-ui.
- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Then run `git log --oneline <old-base>..main --
      crates/jetty-config crates/jetty-ui/src/settings_dialog crates/jetty-ui/src/app/settings_dialog
      crates/jetty-ui/src/settings_state.rs crates/jetty-ui/src/shortcuts.rs crates/jetty-ui/src/app/headless.rs
      crates/jetty-ui/src/app/render_changes.rs docs/user/keyboard.md docs/user/settings.md`, and re-read each change
      against this plan. links-core shares `jetty-config`'s re-exports, and drag-select shares `keyboard.md`.
      Rebuild.
- [ ] Gate: `scripts/check.sh` with every count, and the untouched check.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and answers, each ruling. Commit
      `docs(plans): the settings dialog plan's ledger of rulings`.
- [ ] Land: `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] Issues, each with the landed sha:
      - close #586, #585, #587, #589, #590, #462, #578, #571 and #603 with `gh issue close N --comment "Landed in
        <sha>: <one line>"`;
      - close #276, naming the items landed and those in "Already done". If anything was left, comment with it
        instead.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md`:
      - walk it section by section; what shipped is in the module docs and `docs/user`;
      - `git grep -n 2026-12-14-settings-dialog` and de-link each hit;
      - delete the file, and commit `docs(plans): retire the settings dialog plan`, naming the sha holding its last
        version;
      - land it.
- [ ] Remove the worktree and the `plan/settings-dialog` branch. Report the ledger and the counts. If Task 4 ran,
      tell the owner to discard `~/Solutions/jetty-settings-followups` and `plan/settings-followups`.

## Ledger of rulings

Base `8bd794d2`; rebased onto `main` at the close (clean, no conflicts); the gate after it: exit 0, Passed: 6480, Failed: 0, Ignored: 40. Each ruling: what, why, cost if wrong.

**Task 0.** Gate at the base: `scripts/check.sh` exit 0, Passed: 6350, Failed: 0, Ignored: 40. Focused counts:
`jetty-config --lib` 262; `jetty-ui --lib settings_dialog` 285, `settings_state` 15, `shortcuts` 77, all 0 failed.
`ProfileCwdError` was not on `main` and `main..plan/settings-followups` was empty, so Task 4 ran here.
`f40bc55b..main` touched none of the plan's paths. Every pre-flight location was where the plan said it would be.

- Gate per task ran in the background beside the read-only task review: a gate took 10-25 minutes. Cost: none.
- T1: `a_failed_save_after_the_dialog_closed_keeps_a_zoom_made_since` also moved into `save_after_close/reload.rs`,
  because the parent was still 414 lines. `tests/profiles.rs`'s helpers stayed private, because child modules see them.
  Cost: none.
- T3: the look test asserts that label-left minus title-left is 0, not `DOT_W + DOT_GAP`, because titles were already
  indented by `DOT_W + 6`. Its break still fails it. `Draft::shortcuts_mut` became `#[cfg(test)]` once it was dead. Nine
  `DOT_W + 6.0` literals and the Profiles list's dot copy now use `row_look`. Cost: none.
- T4: the test asserts the exact `Display` text, because the containment check could not fail under the named break.
  rustfmt reflowed `lib.rs`'s sorted re-export block; a new name can't be appended there. Cost: one rebase conflict at
  most (none happened).
- T5: `{key:.64?}` never shortened (`Debug` for `str` ignores precision), so the long-value case could not fail under
  the old text search. It was kept as a guard of the value path, and the three cases are separate tests. The loader
  message was then fixed in the final wave (#641). Cost: none.
- T7: the red is the named-break run, since dropping the reopen is today's behaviour. Cost: none.
- T8: the Done-when test failed (`crisp-dark`), so the fix branch was taken. The named break does not fail the #451 test,
  because `edited_file()`'s scheme equals the base's, but it fails three other tests. A held reload also holds Save keys
  that do not preview (`[keys]`, profiles) at the window's value until the answer, per "each of the Save's keys". Cost:
  a reload's `[keys]` change shows one Save answer later.
- T9: the red was behavioural only. The plan's `keyboard.md` sentence ("are one key press") was wrong for
  `ctrl+equals`/`ctrl+shift+equals` and `ctrl+equals`/`ctrl+shift+plus`, because the relation is not transitive. It now
  names the four clashing pairs. The loader test pins the exact message and that `[keys]` keeps the defaults. Cost: a
  doc wording change.
- T10: egui clears the focus on a plain Escape before app code runs (`memory/mod.rs:614`), so
  `ctx.text_edit_focused()` could never fire. The dialog asks egui whether its remembered field
  `had_focus_last_frame`, which is the decided "a text field focused at the frame's start". Only a plain Escape is the
  field's. `a_duplicate_name_is_refused_and_moves_nothing` needed no extra Escape (its Save click takes the focus), and
  `closing_with_an_invalid_text_asks_first` got one. `headless.rs` has two extra small hunks forced by its one body. Only
  a font drop-down leaves its empty choice's name out of the list: in `names`, the filter hid a profile named
  "First profile". Cost: none.
- Final review: the #589 re-check runs list-order passes until one accepts nothing, because one pass left a 3-row
  rotation stale. The passes are capped and the cap is documented, so a broken guard fails a test instead of hanging.
  `recheck` moved to `profile_fields/recheck.rs` (the parent was 407 lines). The re-check returns early when no field
  has a problem. Reset's no-default and profile-held paths are tested. The env-name shortening uses
  `jetty_core::truncate_chars`. `control()` is a 41-line dispatcher, with its kinds in `controls/kinds.rs`. Cost: none.
- Filed: #639 and #640 (two test flakes seen under load, outside this plan), and #641 (the env-name message, fixed
  here).
