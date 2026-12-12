# UI Loose Ends Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the follow-ups plan 17 filed against the window: two settings bugs it pinned (#450, #451), the
input method with no terminal (#453), the link worker's test hook (#424), the tray's last `SettingChange` (#459),
a conformance suite for `SettingsPort` (#460), and the three items left on #461.

**Architecture:**
- **Settings (#450, #451).** A menu's tab choice is stored where the panel's open state already is: in the file's
  values as the window keeps them, so the dialog, a preview and Cancel all see it. `WindowSettings` loses its own
  `tab_style` and `tab_position` copies. A pending Save remembers its edits and whether a file read applied while it
  was pending. A Save that fails because the writer stopped then puts back only its own keys, and only if no file
  read applied meanwhile.
- **The input-method gate (#453).** `ime::allowed` is on only for `InputOwner::Ime` and `InputOwner::Terminal`.
  Plan 18's Task 15 edits the same `match`, so Task 3 is written to rebase in either order (below).
- **Injected job runner (#424).** `LinkWorker` runs its jobs through an `Executor`: a thread in production, the
  caller's thread in tests. `send` has one path, and the hook scan's one exception goes.
- **One edit vocabulary (#459).** The tray writes a `SettingEdit` built from the catalogue. `SettingChange` and
  `write_setting` are deleted.
- **A contract suite (#460).** `jetty_ui::conformance::settings_port_conformance`, behind a `conformance` feature as
  in `jetty-core` and `jetty-platform`. It runs against the `apps/client` adapter, `FilePort` and `TestPort`.
- **#461.** The module-docs scan reads every parent module. The Keypad Begin repeat is kept and pinned. The hand-built
  key events move onto `crate::test_events`.
- **Not changed:** `crates/jetty-ui/src/overview/`, `app/overview.rs` and `search.rs` (plan 18 rewrites them and
  runs in parallel); the wire; what any key, click or message does, except the decisions table's rows.

**Tech Stack:** Rust 1.100, edition 2024; eframe/egui 0.38. No new dependency (`tempfile` is already a
dev-dependency of `jetty-ui`, `apps/client` and `apps/tray`).

**Spec:** issues #450, #451, #453, #424, #459, #460, #461 (its three open items; the other two were done in
`b204d6d9` and `627fb64c`). Read each with `gh issue view <n> --comments`; the issue wins where this plan is silent.
Context: plan 17's file `docs/superpowers/plans/2026-12-10-review-17-ui-app-split.md` and its "Ledger of rulings"
(P1, R1, R4, T6, T8-a). **Binding:** `docs/engineering/standards.md` §1.3 (conformance suites, port contracts), §3;
ADR-0006 (vocabulary); ADR-0025 (input methods).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Where a menu's tab choice lives until the file has it (#450) | `WindowSettings` keeps its own `tab_style`/`tab_position`. The file's values keep the older tab setting. The dialog is built from those values, so it shows the older value. Any edit in that dialog previews it, and `follow` then turns the tab bar back to the older value. | The choice is set in the file's values as the window keeps them, as `set_panel_open_for_agents` does. `hold_pending` already keeps it through a reload. `tab_style()`/`tab_position()` read `get()`. The two fields and `reload`'s extra hold for them go. One copy of each setting, so the dialog, the preview, Cancel and Save all agree. A write that fails behaves as today: the next reload brings the file's value back. | Overlay the window's tab values onto the dialog's base in `open_settings`. That is one line, but two copies stay, and the next held setting repeats the bug. |
| What a Save does when it fails because the writer stopped (#451) | It puts back the whole base from before the Save. That undoes a reload applied meanwhile, and a menu choice made meanwhile. | It puts back only the Save's keys, set to the base's values. If a file read applied while the Save was pending, the window already shows the file, and those keys stay as they are. Nothing else changes. Reloads come from the writer thread, so a read that applied came from before the Save's write. | Compare each key with the value the Save wrote. That misreads a file that already held that value. Applying the whole base is today's bug. |
| The input method with no terminal (#453) | `allowed` is true for `InputOwner::Nobody`. A composition can start, and its commit goes nowhere. | Off. The `match` stays exhaustive: `Nobody` joins the off arm, so a new owner still forces a decision. ADR-0025's Availability bullet gains "a terminal has the keyboard". | A positive `matches!(owner, Ime(_) \| Terminal(_))`. A new owner is then off by default, with no prompt from the compiler. It conflicts with plan 18 just as much. |
| How the link worker runs jobs in tests (#424) | A `#[cfg(test)] Mode::Inline` variant, and a `#[cfg(test)]` arm inside `LinkWorker::send`. | `pub(super) trait Executor { fn run(&mut self, job: Job) -> Result<(), Job>; }`, as the issue suggests. A thread executor in production, an inline one built only under test. `send` has one path; a job given back fails as today and turns the worker off. | A generic `LinkWorker<E>`: a type parameter on `ClientApp`'s field for a test-only choice. |
| `SettingChange` and `write_setting` (#459) | Only the tray uses them in production. About 55 test lines in `jetty-config` and `apps/client` build edits with them. | Delete both. The tray builds `entry("tray.enabled")`'s edit and calls `write_settings`. A missing entry is a `ConfigError::Edit`, never a panic. Tests build edits through the catalogue. `choices_match_the_loader` already guards the spelling that `a_setting_change_writes_the_catalogue_spelling` checked. | Keep `SettingChange` for tests: a second vocabulary that only tests speak, which `jetty-ui` dropped in plan 17. |
| Where the `SettingsPort` suite lives, and what it runs on (#460) | Nothing. The issue says no suite exists in the repo; `jetty-core` and `jetty-platform` do have them (`conformance` feature). | `crates/jetty-ui/src/settings_port/conformance.rs`, exported as `jetty_ui::conformance` under `#[cfg(any(test, feature = "conformance"))]`, as in `jetty-core`. A `PortHarness` supplies what the trait cannot: a fresh port, a barrier, a stop. It runs against the adapter, `FilePort`, and `TestPort` with a file attached. `TestPort`'s fed mode, where the test plays the writer, is outside the contract (the suite's doc says so). | Run the suite only in `apps/client`: the two test doubles could drift from the adapter unnoticed, which is #460's point. |
| The test ports and `set_wake` (#460) | `FilePort` and `TestPort` ignore `set_wake`. | Both honour it, as the adapter does (a slot the thread calls; `TestPort` also calls it when a read is fed). The suite's wake case needs that. | Exempt test ports from the wake case: the suite would then not check what the window's repaint relies on. |
| How the suite stops a `SettingsFile` port's writer (#460) | Nothing in the API stops the writer thread while its owner holds it. | The harness sets a wake that panics, then causes a read. That is how the writer really dies (it does not catch unwinding; Task 0 confirms). The harness returns once `is_running()` is false, waiting on state with a deadline and never sleeping. `TestPort` uses its `stop()`. | A public `SettingsFile::stop`: production API added only for tests. |
| The module-docs scan's reach (#461) | It scans only `lib.rs` and `app.rs`, and requires every `mod` they declare, `tests` included. | Every file that declares a module. A child named exactly `tests` is exempt everywhere (17 files would otherwise each have to name it). Other test-only modules (`overlay_tests`, `test_views`, `save_after_close`) count. `overview/` is skipped while plan 18 owns it (Task 7). | Require `tests` too: one doc line in 17 files that adds nothing. |
| A Keypad Begin repeat held with Alt, and a same-frame `Text` (#461) | The `Text` is typed: as Keypad `*` with the tap's modifiers when a tap record matches it, else as bare text. The old chain dropped it. | Keep, and pin it. The text is another key's (Keypad `*` is the only key that sends `Text` with no egui press); dropping it loses a key the user pressed. That is plan 17's T8-a rule. | Drop it: Alt+Keypad `*` tapped while Begin is held would be lost. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh ui-loose-ends`. Never commit on `main`. The session lands
  itself with `scripts/land.sh` after the closing task, then removes its worktree and branch.
- **Plan 18 runs in parallel.** Do not touch `crates/jetty-ui/src/overview/`, `app/overview.rs` or `search.rs`.
  Plan 18's Task 15 edits `ime::allowed` and its tests, `key_mode.rs`, `app/modes.rs` and `app/pointer.rs`. This
  plan touches only `allowed`'s `match` and doc, plus a new test and one renamed test (Task 3). Plan 18 also edits
  `mirror.rs` (Task 3 of that plan) and `app/search.rs` (Task 12 of that plan); this plan touches one doc block and one test literal there.
- TDD: show every new check failing once before you trust it. The gate is `scripts/check.sh`. Report counts
  ("Passed: N, Failed: 0"), never "tests pass". If the keeper tests fail on a missing `target/debug/jetty-keeper.d`,
  that is #436: run `cargo build -p jetty-keeper-app` once and re-run.
- Conventional Commits scoped by crate (`fix(jetty-ui): …`, `refactor(jetty-config): …`, `test(jetty-ui): …`).
  Stage by path. `Fixes #<n>` goes on the commit that fixes an issue fully, `Refs #<n>` on any other.
- Keep a ledger of rulings: each deviation from this plan, the reason, and the cost if wrong. A test whose
  expectation changes is a ledger line with the reason. At the end, write it into this file as
  "## Ledger of rulings" (as plan 17 did) and report it.
- No behaviour change beyond the decisions table. A user-visible difference found on the way is pinned by a test of
  today's behaviour and recorded as a ruling; a bug found is a new issue.
- Standards: no `unwrap`/`expect` outside tests (the suite is a test helper: a module-level `allow` with a reason, as
  `jetty-core`'s `store_conformance.rs` has); `thiserror` in libraries; nothing blocks the render loop; no sleep as
  synchronisation in a test (wait on a channel with a deadline, or on state with a deadline); ADR-0006 vocabulary.
- Paths written `app/…` are under `crates/jetty-ui/src/`.

## Review Focus

1. **A tab choice still pending when the settings dialog opens and is edited.** The tab bar must not flip back, and
   Save must not write the older tab value. *Pinned in Task 1.*
2. **A writer that stops while a Save is pending, after a reload or a menu choice.** Expected: neither is undone.
   *Pinned in Task 2.*
3. **The last terminal goes while a preedit shows.** Expected: the composition ends with one interrupt, and a late
   commit types nothing anywhere. *Pinned in Task 3.*
4. **The link worker stops mid-session.** Expected: an Open fails at once with its notice, and later jobs never reach
   a dead executor. *Pinned in Task 4.*
5. **Hide Permanently in the tray.** Expected: `tray.enabled = false` is written and the file's comments are kept.
   *Pinned in Task 5.*

## Out of scope

- Plan 18's files, above. **`overview/overlay_tests.rs`'s two hand-built key events** stay for plan 18 (the
  dispatch excludes them).
- Renaming `WindowSettings` (the ui-structure-pass plan, `2026-12-12-ui-structure-pass.md`, runs after this plan and
  owns that row).
- #461's two items already done (`b204d6d9`, `627fb64c`).

## Ledger of rulings

Executed 2026-12-12 (base main 273ed58d; rebased onto 41187a11 before the final review). Plan 18 had not landed, so
Task 3's off arm has no `Menu` and Task 7 keeps the `overview/` skip. Each ruling: what, why, cost if wrong.
Follow-ups filed: #464 (remove the `overview/` skip once plan 18's docs land), #465 (three older tests with the same
500 ms pending race).

- Task 0: all seven issues open; no `catch_unwind` in the writer, so a panicking wake ends it; no way to make a tab
  choice while the settings dialog is open (dialogs are `egui::Modal`, menu mode ends when a dialog opens, the palette
  refuses), so Task 1 adds no such case. Baseline gate: Passed: 4989, Failed: 0, Ignored: 30. Closing gate at 9aa60634 (rebased): Passed: 5014,
  Failed: 0, Ignored: 30; script tests Passed: 186, Failed: 0.
- R0-1: "search.rs" in the do-not-touch list is `crates/jetty-ui/src/search.rs`; `app/search.rs` gets only Task 7's
  test literal, as Global Constraints allow — cost: one trivial conflict with plan 18's Task 12.
- R0-2: Task 5 also removes `write_setting` from `jetty-config`'s `layering.rs` ban list and matcher case (missing from
  its file list) — cost: none.
- R0-3: the roadmap's Kickoff says "does not land"; the owner's kickoff for this session said land. The owner's
  instruction won — cost: a branch landed that the owner wanted to read first.
- T1 (changed expectation): `a_reload_keeps_a_value_whose_write_is_pending` now expects `get().tabs` to hold the
  pending choice (Scroll/Bottom), as the decisions table says.
- T2 (changed expectations): the pinning test is renamed `a_stopped_writer_keeps_a_reload_applied_while_its_save_was_pending`
  and flipped; `a_failed_save_after_a_reload_applied` calls `without_save` and gains an outside scheme, because the
  brief's case could not tell the read flag's two outcomes apart.
- T2-1: a menu choice on one of the Save's own keys, made while the Save is pending, goes back to the base when the
  writer stops with no read applied since. The decisions table puts back every key the Save named, and that choice's
  write failed too, so the window then matches the file. After a reload applied, it is kept (nothing is put back).
  The docs say a choice of a key the Save did not name stays — cost: one re-pick of a menu item after a writer failure.
- T3 (changed expectation): `today_the_input_method_stays_on_with_no_terminal` became
  `the_input_method_is_off_with_no_terminal` (it pinned #453).
- T3-1: the reconnect case asserts that the preedit ended, `platform_output.ime` is `None`, and no interrupt is left,
  not "one interrupt": with the input method off, `ime_output` drops the interrupt by design, and disabling it is the
  platform's signal, as on the Mode and Dialog paths — cost: an input method that ignores a disable keeps a stale
  composition, as today on those paths.
- T4: `an_open_with_no_worker_fails_at_once` builds through `LinkWorker::new(|_| None)`; a private test-only
  `inline_with` serves both inline constructors.
- T5-1: `jetty-config`'s tests build edits with `test_support` helpers, not `entry(key).edit`, as the brief allows
  inside that crate — cost: those tests do not exercise `Entry::edit` for their keys (the catalogue's tests do).
- T5-2: `jetty-ui`'s `layering.rs` matcher string naming `SettingChange` became `SettingEdit` (beyond "the ban line
  and its matcher case"), so the grep prints nothing — cost: none.
- T5 (deleted tests): `a_setting_change_is_a_general_edit` and `a_setting_change_writes_the_catalogue_spelling`;
  `choices_match_the_loader` covers the spelling.
- T6-1: `stop_with_a_panicking_wake` is public in `jetty_ui::conformance`, beyond the brief's interface: the
  `FilePort` and adapter harnesses share the decisions table's stop — cost: one more public test-helper name.
- T6-2: the panicking wake uses `resume_unwind`, which skips the panic hook, so the output stays clean and no global
  hook is set; the writer's `Drop` ignores the joined panic — cost: none found.
- T6 (first red): both runs failed first on the stopped case, not the wake case the plan predicted, because that case
  runs first: `FilePort`'s stop relied on its no-op `set_wake`, and `TestPort`'s file still saved after `stop`.
- F-1 (final review): the suite checked `is_pending` right after `save` on a writer with the 500 ms delay, a race
  under load. Every harness now starts its writer with a delay that never runs out (`NEVER`), and
  `PortHarness::start`'s doc says so; shown failing with a 1 ms delay and a stall. The three older tests with the same
  race predate this plan: #465 — cost: a rare flaky failure until #465 is done.
- T7-1: the module-docs scan reads every `.rs` under `src/`, not only `scan_crate`'s set, which leaves out test-only
  parents such as `app/settings_view/tests.rs` — cost: none. Its list matched the plan's, less `settings_port.rs`
  (Task 6 named `conformance` there).
- T7-2: the Keypad Begin + Alt test pins Alt's bit on the tapped star's press only; its release takes the frame's
  modifiers by design, and the test's release frame sets none. Not a bug, no issue — cost: the release's bit is
  unpinned.
- Minor findings left as they are (the final review's triage): a few long doc lines; four adversarial cases in one
  Task 1 test; `without_save` skips an edit with no catalogue entry (every Save edit comes from it); `PendingSave`
  keeps whole edits; no test drives `ThreadExecutor`'s give-back through a dead thread (same as before); the
  conformance suite's broken-wake case waits its full 10 s; the scan does not read inline `mod x { … }` blocks.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts and every answer below
      in the ledger.
- [ ] Each issue is still open: `for n in 450 451 453 424 459 460 461; do gh issue view $n --json state --jq .state; done`.
- [ ] Plan 18's state, which decides Task 3's resolution and Task 7's skip:
      `git grep -n 'Menu(Over' -- crates/jetty-ui/src/key_mode.rs crates/jetty-ui/src/app/ime.rs` (plan 18's Task
      15 landed if this prints); `git log --oneline main --grep '#456\|#452\|#217'`.
- [ ] Re-locate what the tasks name. At `e2722e68`:
      `grep -n 'tab_style:\|tab_position:\|fn hold_pending\|fn follow\|fn hold_save\|struct PendingSave' crates/jetty-ui/src/window_settings.rs`;
      `grep -n 'fn save_failed\|fn writer_gone\|fn open_settings' crates/jetty-ui/src/app/settings_view.rs`;
      `git grep -n 'fn today_a_stopped_writer\|fn today_the_input_method_stays_on' -- crates/jetty-ui/src` (two);
      `grep -n -A5 'pub(super) fn allowed' crates/jetty-ui/src/app/ime.rs`;
      `grep -n 'HOOK_EXCEPTIONS\|fn the_module_docs_name_every_module' crates/jetty-ui/src/layering.rs`;
      `grep -n 'Mode::Inline\|cfg(test)' crates/jetty-ui/src/app/link_worker.rs`;
      `git grep -c 'SettingChange' -- crates apps tools tests` (55 lines in 8 files);
      `git grep -n 'write_setting\b' -- crates apps tools tests`;
      `grep -n 'fn set_wake' crates/jetty-ui/src/settings_port/fake.rs` (two no-ops);
      `git grep -n 'physical_key: None' -- crates/jetty-ui/src` (search, select_mode, palette tests, overlay_tests).
- [ ] Find out what the tasks depend on:
      - Whether the writer survives a panicking wake: `grep -n 'catch_unwind' crates/jetty-config/src/io/settings_file.rs`
        must print nothing. If it prints, Task 6's stop needs another route: ask the owner.
      - Whether a tab choice can be made while the settings dialog is open (a menu click, the palette, menu mode):
        read the dialog's modality in `app/dialogs.rs` and the menu bar's `dialog.is_open()` checks. Record the answer
        for Task 1.
      - Which parent modules miss a module in their `//!` docs, ignoring `tests`. Expected at `e2722e68`: `command.rs`,
        `menus.rs`, `menus/mode.rs`, `mirror.rs`, `palette.rs`, `settings_dialog.rs`, `settings_port.rs`,
        `app/settings_view.rs`, `app/settings_view/tests.rs`, and `overview/mod.rs` (`actions`, `model`,
        `overlay_tests`). Task 7 reproduces this list with the real scan.

## Task 1: A tab choice the file does not have yet is the window's value everywhere (#450)

- **Issue:** #450.
- **Files:** Modify `crates/jetty-ui/src/window_settings.rs` (module doc, `WindowSettings`, `choose_tab_style`,
  `choose_tab_position`, `follow`, `reload`, `new`). Test: `window_settings/tests.rs`, `app/settings_view/tests.rs`.
- **Requirement:** `choose_tab_style` and `choose_tab_position` set the value where `set_panel_open_for_agents` sets
  its value, and queue the save as today. `tab_style()` and `tab_position()` return `get()`'s. The `tab_style` and
  `tab_position` fields, and `reload`'s separate hold of them, are deleted; `hold_pending` keeps a pending choice.
  The docs of the module, `file` and `reload` say so.
- **Interfaces:** signatures unchanged: `choose_tab_style(&mut self, TabStyle)`, `choose_tab_position(&mut self,
  TabPosition)`, `tab_style(&self) -> TabStyle`, `tab_position(&self) -> TabPosition`.
- **Tests:**
  - New, in `app/settings_view/tests.rs` beside `a_reload_while_open_keeps_previewing_the_draft`:
    `a_dialog_opened_while_a_tab_choice_is_pending_shows_that_choice`. State: `ClientApp::for_test()`,
    `app.test_port().hold_saves()`, `app.set_tab_style(TabStyle::Scroll)`, then `open(&mut app)`. Assert:
    `the_dialog(&mut app).draft.value(entry("tabs.style"))` is `"scroll"`. Adversarial cases:
    - An edit of another entry (`set(…, "colors.scheme", …)`, then `preview_settings`) leaves `tab_style()`
      `Scroll`; today it turns `Wrap`.
    - A reload of the older file (`reload_file(Settings::default())`) while the dialog is open keeps the draft's
      base `Scroll`.
    - Cancel leaves `Scroll`.
    - Save with no tab edit sends no `tabs.style` edit (`take_batches`).
    - After `write_saves()`, a reload of the older file shows `Wrap`, as today: a failed write is not kept.
    - If Task 0 found that a tab choice can be made with the dialog open, add that case and pin what it does.
  - Changed, in `window_settings/tests.rs`: `a_reload_keeps_a_value_whose_write_is_pending`. Its two assertions that
    `get().tabs` keeps the older file's tabs flip to the choice (a ledger line). The rest is unchanged.
- [ ] Write the new test. Run `cargo test -p jetty-ui a_dialog_opened_while_a_tab_choice`. Expect the draft to show
      `wrap`.
- [ ] Implement. Run `cargo test -p jetty-ui`; record counts. Check:
      `grep -n 'tab_style:\|tab_position:' crates/jetty-ui/src/window_settings.rs` prints nothing.
- [ ] Commit: `fix(jetty-ui): a pending tab choice is the window's value in the settings dialog too` (`Fixes #450`).

## Task 2: A stopped writer puts back only what its Save changed (#451)

- **Issue:** #451.
- **Files:** Modify `crates/jetty-ui/src/window_settings.rs` (`PendingSave`, `save_now`, `hold_save`, `reload`),
  `app/settings_view.rs` (`save_failed`). Test: `app/settings_view/tests/save_after_close.rs`,
  `app/settings_view/tests.rs` (`pending_save` passes the draft's edits).
- **Requirement:** `PendingSave` holds the Save's edits (cloned before they go to the port), and a flag that
  `reload` sets when a read of the file applies while the Save is pending. When the Save fails with no file read to
  apply (the writer stopped), the window applies `without_save`'s result through `on_settings_loaded`, as today. A
  newer settings dialog rebases onto it the same way. The size at opening follows the applied settings through
  `opened_font_px_after`, as the branch with a read already does. Accessors left with no caller are deleted. The
  error banner is kept as today. `save_failed`'s doc says what is put back.
- **Interfaces:** `WindowSettings::without_save(&self, save: &PendingSave) -> Settings`: the file's values as the
  window keeps them; when no read applied since the Save, each key the Save named is set back to the base's value
  (`entry(key).write(&mut s, &entry(key).read(&base))`). `#[cfg(test)] hold_save(&mut self, edits:
  Vec<SettingEdit>, base: Settings, opened_font_px: f32)`.
- **Tests** (in `save_after_close.rs`; state from `open`, `set`, `preview_settings`, `pending_save`,
  `cancel_saving`, `hang_up`, `settings_frame`, `edited_file`):
  - Flipped and renamed: `today_a_stopped_writer_undoes_a_reload_applied_while_its_save_was_pending` becomes
    `a_stopped_writer_keeps_a_reload_applied_while_its_save_was_pending`. Expected: `*get() == edited_file()`,
    `tab_style()` is `Scroll`, the notice is `WRITER_STOPPED`.
  - New: `a_stopped_writer_keeps_a_menu_choice_made_while_its_save_was_pending`. The Save sets `colors.scheme`. With
    its dialog gone, `set_tab_style(Scroll)`. Then `hang_up`. Expected: the scheme is back to the base's and the tab
    style is still `Scroll`. Today both go back.
  - Adversarial: a newer settings dialog is open when the writer stops. Its draft's base is the restored settings,
    and its preview shows over them.
  - Unchanged and passing: `a_failed_save_after_the_dialog_closed_is_not_silent` (no reload: the base comes back,
    the zoom and the banner are kept) and `a_failed_save_after_the_dialog_closed_keeps_a_zoom_made_since`.
- [ ] Rename and flip the pinning test, and write the new one. Run `cargo test -p jetty-ui a_stopped_writer_keeps`.
      Expect both to fail.
- [ ] Implement. Run `cargo test -p jetty-ui`; record counts.
- [ ] Commit: `fix(jetty-ui): a stopped writer puts back only what its Save changed` (`Fixes #451`).

## Task 3: The input method runs only when a terminal owns the keys (#453)

- **Issue:** #453.
- **Files:** Modify `crates/jetty-ui/src/app/ime.rs` (`allowed`'s `match` and doc; a new test),
  `app/ime_tests.rs` (one test renamed and flipped), `docs/adr/0025-kitty-switch-and-input-methods.md` (the
  Availability bullet; an amendment on the Status line, as the 2026-12-09 one), `docs/user/keyboard.md` (the "Input
  methods are off" bullet: also "when no terminal is open").
- **Requirement:** `allowed(setting, focused, InputOwner::Nobody)` is false. The `match` stays exhaustive. Its doc
  loses "With no terminal (nobody owns the keys) IME still runs, as before".
- **Rebase rule (whichever of this task and plan 18's Task 15 lands second resolves):** the off arm is the union of
  both sides' off arms: `Dialog | Menu(_) | Overview | Mode | Nobody => false`; the on arm is `Ime(_) | Terminal(_)
  => true`. The doc keeps plan 18's owner list and drops the "still runs" sentence. This task does not edit the `off`
  array in `ime_allowed_only_with_the_keyboard` or the cases of `the_input_method_runs_only_when_a_terminal_owns_the_keys`,
  because plan 18 extends both. Its checks are a new test and the renamed one, so those two never conflict. Write this rule
  in the commit message too.
- **Tests:**
  - New, in `app/ime.rs`'s tests: `ime_is_off_when_nobody_owns_the_keys`: `!allowed(true, true, InputOwner::Nobody)`.
  - Renamed and flipped, in `app/ime_tests.rs`: `today_the_input_method_stays_on_with_no_terminal` becomes
    `the_input_method_is_off_with_no_terminal`. Expected: `platform_output.ime` is `None`, and a preedit and a commit
    send nothing. Adversarial (Review Focus 3): a preedit shows on terminal 1, then the window loses its workspace
    through a reconnect's `reset`, as `a_reconnect_ends_every_drag_and_forgets_every_held_press` in
    `app/session_tests.rs` sets it up. The next frame ends the preedit with one interrupt (`take_interrupt` once),
    and a commit in the frame after types nothing. This case already passes today (`ImeUi::moved` ends the preedit);
    it guards that the gate change keeps it.
- [ ] Write both tests. Run `cargo test -p jetty-ui ime_is_off_when_nobody` and
      `cargo test -p jetty-ui the_input_method_is_off_with_no_terminal`. Expect both to fail.
- [ ] Implement; edit the ADR and the user doc. Run `cargo test -p jetty-ui`; record counts.
- [ ] Commit: `fix(jetty-ui): the input method is off when no terminal owns the keys` (`Fixes #453`), with the
      rebase rule in the body.

## Task 4: The link worker's jobs run through an injected executor (#424)

- **Issue:** #424.
- **Files:** Modify `crates/jetty-ui/src/app/link_worker.rs`, `app/link_worker/tests.rs`, `layering.rs`
  (`HOOK_EXCEPTIONS`); callers of `LinkWorker::inline` and `inline_asking_login_shell` only if their path changes
  (`app/help.rs`, `app/links_tests.rs`, `app/dialogs/tests.rs`).
- **Requirement:** `Mode` is gone. `LinkWorker` holds `Option<Box<dyn Executor>>`. `send` hands the job to the
  executor; a job given back logs once, turns the worker off, and answers through `Reply::not_run` as today. With no
  executor it answers at once. The thread executor's loop is today's (the login-shell ask first, batching,
  `prune_superseded`, a wake per reply). The inline executor runs each job on the caller's thread and is compiled
  only under test, as a whole item, never as an arm or statement inside a production function. `LinkWorker::spawn`'s
  signature is unchanged. The module doc's last paragraph describes the executor.
- **Interfaces:** `pub(super) trait Executor { fn run(&mut self, job: Job) -> Result<(), Job>; }` in
  `app/link_worker.rs`; one constructor every path uses, `LinkWorker::new(start: impl FnOnce(Sender<Reply>) ->
  Option<Box<dyn Executor>>) -> Self`; `#[cfg(test)] LinkWorker::inline(files, desktop)` and
  `inline_asking_login_shell(files, desktop)` keep their signatures.
- **Tests:**
  - New, in `app/link_worker/tests.rs` beside `an_open_with_no_worker_fails_at_once`:
    `a_job_the_executor_gives_back_fails_and_the_worker_stays_off`. State: a test executor that gives back every job
    and counts calls. Expected: an Open answers `Opened` with `Err("Jetty's link worker is not running")`. A Facts job
    gets no answer. After the first give-back, the executor is never called again (count 1). Adversarial: the first
    job given back is a Facts job, then an Open is sent (it fails at once, with no executor call).
  - `an_open_with_no_worker_fails_at_once` and `the_thread_answers_and_wakes_the_window` pass, constructing through
    `new`.
  - `production_functions_carry_no_test_hooks` passes with no exception.
- [ ] Delete the `HOOK_EXCEPTIONS` entry. Run `cargo test -p jetty-ui production_functions_carry_no_test_hooks`.
      Expect it to fail on `app/link_worker.rs: send (1)`. Write the new link-worker test; expect a compile error
      (no `Executor`).
- [ ] Implement. Delete `HOOK_EXCEPTIONS` and its check if nothing is left in it (the scan then has no exceptions;
      its doc says so). Run `cargo test -p jetty-ui`; record counts. Check:
      `grep -n 'cfg(test)' crates/jetty-ui/src/app/link_worker.rs` shows only whole items and the `mod tests` line.
- [ ] Commit: `refactor(jetty-ui): the link worker runs its jobs through an injected executor` (`Fixes #424`).

## Task 5: The tray writes a `SettingEdit`; `SettingChange` goes (#459)

- **Issue:** #459.
- **Files:** Modify `apps/tray/src/config_writer.rs`; `crates/jetty-config/src/schema/edit.rs` (the enum, its
  `impl`, its two own tests, the test helpers), `schema.rs`, `lib.rs`, `io.rs` (doc and re-export), `io/write.rs`
  (`write_setting` and its tests), `io/settings_file/tests.rs`; `apps/client/src/settings_port.rs` (tests);
  `crates/jetty-ui/src/layering.rs` (the `write_setting` ban line and its matcher case).
- **Requirement:** `hide_permanently` builds its edit with `entry("tray.enabled")` and `Entry::edit`, then calls
  `write_settings`. The lock warning stays. A missing entry returns `TrayError::Config(ConfigError::Edit { .. })`.
  `SettingChange` and `write_setting` are deleted, so `git grep -n 'SettingChange\|write_setting\b' -- crates apps
  tools tests docs` prints nothing outside `docs/superpowers/`. Tests build edits through the catalogue
  (`entry(key)` and `edit`), or with `jetty-config`'s `test_support::edit` inside that crate.
- **Tests:**
  - New, in `apps/tray/src/config_writer.rs`: `hiding_the_tray_writes_tray_enabled_false_and_keeps_comments`
    (Review Focus 5). State: a tempdir `config.toml` holding a comment and `[tray]\nenabled = true`. Expected: after
    `hide_permanently`, the file loads with `tray.enabled == false` and the comment is still there. Adversarial: a
    missing file (it is created, as `write_settings` does today); a file with an error in another table (the edit is
    still written, as `edit_text`'s rule allows).
  - Every rewritten test keeps its name and what it asserts. The two `a_setting_change_*` tests in `edit.rs` go
    (a ledger line: `choices_match_the_loader` covers the spelling).
- [ ] Write the tray test. It passes on today's code, so show it failing once: write `true` instead of `false`, run
      `cargo test -p jetty-tray-app hiding_the_tray`, see it fail, restore.
- [ ] Move the tray onto `write_settings`. Delete `SettingChange` and `write_setting`, and follow the compiler through
      the tests. Run `cargo test -p jetty-config`, `cargo test -p jetty-ui`, `cargo test -p jetty-client-app` and
      `cargo test -p jetty-tray-app`; record counts. Run the grep above.
- [ ] Commit: `refactor(jetty-config): the tray writes a SettingEdit; SettingChange and write_setting go`
      (`Fixes #459`).

## Task 6: One conformance suite for `SettingsPort` (#460)

- **Issue:** #460.
- **Files:** Create `crates/jetty-ui/src/settings_port/conformance.rs` and `settings_port/conformance/tests.rs`.
  Modify `crates/jetty-ui/Cargo.toml` (`[features] conformance = []`, with a comment as in `jetty-core`'s),
  `settings_port.rs` (the module line and its doc; the trait's doc names the suite), `settings_port/fake.rs`
  (`set_wake` honoured; `TestPort`'s `stop` stops its file's saves and answers too), `lib.rs` (an inline
  `#[cfg(any(test, feature = "conformance"))] pub mod conformance { pub use … }`, as `jetty-core`'s);
  `apps/client/Cargo.toml` (`[dev-dependencies] jetty-ui = { workspace = true, features = ["conformance"] }`),
  `apps/client/src/settings_port.rs` (a harness and the run).
- **Requirement:** One suite, run against each implementation. It checks the trait's documented contract:
  - **The order of reads.** Two `save_now`s are answered by two `FileRead::Saved`, in order, each carrying its own
    edit's value. No other read comes.
  - **A pending key.** After `save(edit of k)`, `is_pending(k)` is true and `is_pending` of another key is false.
    After the harness's `settle`, `is_pending(k)` is false and the next Save's read-back holds the value.
  - **A stopped writer.** After the harness's `stop`, `is_running()` is false and `save_now` returns false. A read
    made before the stop can still be taken. A `save` after the stop leaves nothing pending.
  - **The wake.** A wake given by `set_wake` is called when a read is ready. A second `set_wake` replaces the first:
    only the second is called.
  - Every wait is a channel receive with a deadline or the harness's `settle`. The suite does no file I/O (the
    harness owns the files), so `the_ui_names_no_file_or_process_io` keeps passing.
- **Interfaces** (`jetty_ui::conformance`):
  ```rust
  pub trait PortHarness {
      type Port: SettingsPort;
      /// A new port over its own new, empty config file, its thread running.
      fn start(&mut self) -> Self::Port;
      /// Returns once everything queued on `port` before the call is done and its reads are ready.
      fn settle(&self, port: &Self::Port);
      /// Ends `port`'s thread as a failure would; returns once `port.is_running()` is false.
      fn stop(&self, port: &Self::Port);
  }
  pub fn settings_port_conformance<H: PortHarness>(harness: &mut H);
  ```
  Harnesses: in `conformance/tests.rs`, one over `FilePort` and one over `TestPort` with `attach_file`; in
  `apps/client`, one over `SettingsFilePort::start_with(…, SettingsFile::start_unwatched)`. For a `SettingsFile`
  port, `stop` is the decisions table's panicking wake. `settle` is `SettingsFile::settle` through the port.
- **Tests:**
  - `the_file_port_meets_the_contract` and `the_test_port_meets_the_contract` (`conformance/tests.rs`);
    `the_adapter_meets_the_port_contract` (`apps/client/src/settings_port.rs`).
  - The suite's own checks, as `jetty-core`'s `flawed(Flaw::…)` tests do: `#[should_panic]` tests on a port that
    wraps `FilePort` with one flaw each: it ignores `set_wake`; it swaps two reads; it says it runs after `stop`; it
    forgets a pending key before the write.
- [ ] Write the suite and the two `jetty-ui` runs. Run `cargo test -p jetty-ui meets_the_contract`. Expect both
      runs to fail on the wake case (today's no-op `set_wake`), and `TestPort` also on the stopped case if its file
      still saves after `stop`. Record what fails.
- [ ] Fix the test ports. Write the flawed-port tests; see each fail for its own flaw. Add the feature and the
      `apps/client` run. Run `cargo test -p jetty-ui`, `cargo test -p jetty-client-app`, and
      `cargo clippy --workspace --all-targets -- -D warnings`; record counts.
- [ ] Commit: `test(jetty-ui): one conformance suite runs against every SettingsPort` (`Fixes #460`).

## Task 7: #461's three items

- **Issue:** #461.
- **Files:** Modify `crates/jetty-ui/src/layering.rs` (the scan); the `//!` docs of each parent the scan lists
  (expected: `command.rs`, `menus.rs`, `menus/mode.rs`, `mirror.rs`, `palette.rs`, `settings_dialog.rs`,
  `settings_port.rs`, `app/settings_view.rs`, `app/settings_view/tests.rs`); `app/keypad_tests.rs`; `app/search.rs`,
  `select_mode.rs`, `palette/tests.rs` (the key literals).
- **Requirement:**
  - **Module docs.** `the_module_docs_name_every_module` checks every file `scan_crate` reads that declares a module.
    A child named exactly `tests` is exempt. Files under `overview/` are skipped by a named constant whose comment
    says plan 18 rewrites those docs (`#217`). If Task 0 found plan 18 landed, there is no skip; fix
    `overview/mod.rs`'s docs instead. Each doc line added says what the module holds, not only its name.
  - **Keypad Begin.** No code change; the decisions table's row is pinned by a test.
  - **Key events.** The three `Event::Key { … physical_key: None … }` literals become `crate::test_events` calls
    (`press`, `release`, `key_event`). The router reads `physical_key.unwrap_or(key)`, so the physical key egui now
    reports changes no outcome. `overview/overlay_tests.rs` is left for plan 18.
- **Tests:**
  - The widened scan, with its finder cases extended: a nested parent (`settings_view/tests.rs` declaring
    `save_after_close`); a `#[cfg(test)] mod tests;` that is exempt; a `#[cfg(test)] mod overlay_tests;` that counts.
  - New, in `app/keypad_tests.rs` beside `keypad_multiply_tapped_while_keypad_begin_repeats_types_its_star`:
    `keypad_multiply_tapped_with_alt_while_keypad_begin_repeats_goes_with_alt`. The same frames, with Alt held on the
    repeat and in the tap's record. Expected: Begin's press and repeat, then Keypad `*` pressed with Alt's bit and
    text `*`, then its release. Adversarial: the same repeat followed by a `Text("x")` that no record matches is typed
    as bare text `x` (T8-a).
- [ ] Widen the scan and its finder cases. Run `cargo test -p jetty-ui the_module_docs_name_every_module`. Expect it
      to list the files Task 0 predicted; record the list. Write each missing doc line; run it again.
- [ ] Write the keypad test. It pins today's behaviour, so show it failing once: assert the text is dropped, see it
      fail, restore.
- [ ] Replace the three literals. Check: `git grep -n 'physical_key: None' -- crates/jetty-ui/src` lists only
      `overview/overlay_tests.rs`. Run `cargo test -p jetty-ui`; record counts.
- [ ] Commits: `test(jetty-ui): the module-docs scan reads every parent module`,
      `test(jetty-ui): a Keypad Begin repeat with Alt types a tapped Keypad star`, and
      `test(jetty-ui): key events in tests come from test_events` (the last with `Fixes #461`; the others `Refs #461`).

## Task 8: Close the plan

- [ ] `git tag backup/ui-loose-ends-pre-rebase HEAD`, then `git -c rerere.enabled=false rebase main`. List what moved
      under you: `git diff --name-only <old-base>..main -- crates/jetty-ui crates/jetty-config apps/tray apps/client docs/adr/0025-kitty-switch-and-input-methods.md`.
      If plan 18 landed: resolve `app/ime.rs` by Task 3's rebase rule. Re-run the module-docs scan: if it fails on a
      module plan 18 added, add that doc line. If `overview/mod.rs` now passes, delete the skip. Rebuild; run
      `scripts/check.sh`; record every count.
- [ ] If plan 18 has not landed and the `overview/` skip remains, file an issue: "remove the module-docs scan's
      overview skip once plan 18's docs land". Name it in the ledger, and tell the owner that plan 18's closing can
      delete the skip.
- [ ] Write the ledger into this file as "## Ledger of rulings" and commit it (`docs(plans): the ui loose ends
      plan's ledger of rulings`).
- [ ] Land: `scripts/land.sh` from the worktree; record the sha it prints (`land: LANDED <sha> on main`). Then
      `gh issue close <n> --comment "landed in <sha>"` for #450, #451, #453, #424, #459, #460 and #461 (any one a
      `Fixes` line already closed gets the comment only). Remove the worktree and the branch.
