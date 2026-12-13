# UI Structure Pass 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every `crates/jetty-ui` file past about 400 non-test lines that the first structure pass did not list is cut
along a seam it already has, or its module doc says why it stays.

**Architecture:**
- **Splits are moves.** Each file below is cut where its types, its glue groups or its helper sets already separate.
  Nothing a key, click or message does changes. No test body changes beyond paths. The `jetty-ui` test count does not
  change.
- **The first pass's rules hold** (`2026-12-12-ui-structure-pass.md`, its "Tasks 6 to 14" rule and its "Ledger of
  rulings"): the measure, the seams (a type with its methods, a group of glue methods for one model, a pure helper set),
  the model-and-glue naming rule in `lib.rs`, "a file past the line says why in its module doc", and the field ratchet
  (no `ClientApp` field gains a second writer file).
- **A cut makes a parent and children.** A file cut in two keeps its path and becomes the parent; the moved code goes
  to child modules in the folder of the same name, named for the model each holds. The parent's `//!` names each child
  (the module-docs scan). Children hold `impl` blocks of the parent's types, so no field widens (T14's ruling). The
  parent re-exports what its importers name today, as `mirror.rs` and `app/settings_dialog.rs` already do, so a cut's
  diff stays in its folder.
- **Two test-only modules are cut like code:** `src/layering.rs` (the source scans) and `app/test_support.rs` (the
  test harness). #505 lists both, and standards §1.3 names files, not production files only.
- **One tidy-up, not a move:** `Flight` in `src/select_mode/queue.rs` gains `Flight::new` and `Flight::deadline`, so its
  fields become private (the first pass left them `pub(super)`, T12).
- **Not changed:** behaviour, the wire, user-visible copy, any file under ~400 lines except as an importer or a cut's
  destination, and the first pass's rulings.

**Tech Stack:** Rust 1.100, edition 2024; eframe/egui 0.38. No new dependency.

**Spec:** issue #505 (`gh issue view 505 --comments`); the issue wins where this plan is silent. Precedent:
`docs/superpowers/plans/2026-12-12-ui-structure-pass.md`, read whole, its ledger included. **Binding:**
`docs/engineering/standards.md` §1.1, §1.3 (a file over ~400 lines is reviewed for a split), §3; ADR-0006
(vocabulary). ADR-0054 (the file-size threshold) is Rejected: §1.3 stands as written.

**Other branches in flight** when this plan was written (2026-12-13, main `4e08fee0`), each from `35499ef0`:
`plan/link-rename` (`app/link.rs` becomes `app/connection.rs`, `Link` becomes `Server`), `plan/dialog-stale-layer`
(#503: a press in the first frame after a dialog closes), `plan/pointer-menu-mode` (#506: the pointer step's menu-mode
refusal), and `plan/preview-followups`. This plan does not wait for them. They touch files this plan cuts or imports
from (`app/test_support.rs`, `app/dialogs.rs`, `app/dialog_slot.rs`, `app/activity.rs`, `app.rs`, `app/pointer.rs`,
the pointer tests). Task 0 finds which have landed and re-measures and re-locates everything; every line count and
item list below is as of `4e08fee0` and is a candidate for Task 0 to check. A branch that lands while this plan runs is
handled at the closing rebase (Task 11).

## The measure and the list

`NONTEST` (the first pass's measure, GNU awk): a file's lines before its top-level `#[cfg(test)] mod … {`, or the whole
file without one. A file whose tests sit in `tests.rs` (`mod tests;`, no brace) counts whole.

```sh
awk '/^#\[cfg\(test\)\]$/{h=FNR;next} h&&/^(pub(\(crate\))? )?mod [a-z_]+ *\{/{print h-1,FILENAME;d=1;nextfile} {h=0} ENDFILE{if(!d)print FNR,FILENAME;d=0}' \
  $(find crates/jetty-ui/src -name '*.rs' ! -name '*tests*' ! -path '*/tests/*') | sort -rn | awk '$1>=395'
```

At `4e08fee0`:

| `NONTEST` | File (under `crates/jetty-ui/src/`) | #505's count | This plan |
|---|---|---|---|
| 1468 | `layering.rs` (test-only) | 1468 | Task 1 |
| 1032 | `app/test_support.rs` (test-only) | 1015 | Task 2 (the upgrade work added 17) |
| 982 | `tabs.rs` | 982 | Task 3 |
| 726 | `app/settings_dialog/draw.rs` | 726 | Task 4 |
| 601 | `app/link_worker.rs` | 601 | Task 6 |
| 578 | `app.rs` | 558 (stays) | stays; Task 9 re-reads its reason |
| 551 | `mirror.rs` | 551 | Task 5 |
| 547 | `conn/mod.rs` | 516 | Task 5 (the upgrade work added 31) |
| 508 | `settings_state.rs` | 508 | Task 4 |
| 493 | `chrome.rs` | 493 | Task 7 |
| 493 | `app/activity.rs` | 493 | Task 7 |
| 483 | `links.rs` | 483 | Task 6 |
| 467 | `app/settings_dialog.rs` | 467 | Task 4 |
| 453 | `term_view.rs` | 453 | Task 6 |
| 451 | `select_mode.rs` | 451 (stays) | stays; Task 10 touches it |
| 451 | `activity.rs` | 451 | Task 7 |
| 448 | `app/dialogs.rs` | 445 (stays) | Task 9 (the optional cut) |
| 433 | `tabs/drag.rs` | 433 | Task 3 |
| 404 | `panes.rs` | 404 | Task 8 |
| 404 | `menus/layout.rs` | 404 | Task 8 |
| 400 | `key_tags.rs` | — | not past the line; not taken |
| 398 | `upgrade.rs`, `overview/preview_state.rs` | — | under; not taken |

No file on #505's list has dropped under the line; none past it is missing from #505.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| The test-only modules (`layering.rs` 1468, `app/test_support.rs` 1032) | Each is one file. §1.3 names files, not production files only, and #505 lists both. | **Cut them like code.** Each scan becomes a child of `layering` with its finder and its tests; the harness splits into its fakes, its frame runner and its pointer helpers. A test-only module is read as often as code: every new window test reads the harness. | Exempt test-only modules in their module docs: the two largest files in the crate stay past the line. |
| `app/dialogs.rs` (448), the optional cut | Its module doc says it stays: `Dialog`'s variants and the dispatcher's `match` belong together. A review noted `Dialog`, `Confirmed` and `PasteFrom` (about 130 lines) could take their own file. | **Take it.** `Dialog`, `Confirmed`, `PasteFrom`, `From<ReopenQuestion>` and `quit_all_dialog` go to `app/dialog.rs`, named for the type it holds. `app/dialogs.rs` keeps the dispatcher and drops its "stays" sentence. The variants are data; the dispatcher reads them, as every opener does. | Keep the module-doc reason: no cost now, and the next variant crosses further. |
| Files at 404 (`panes.rs`, `menus/layout.rs`) | 4 lines past the line. | **Cut them.** Each has a clean seam (`RatioOverrides`; the window's list rows), and the next change that grows either would have to cut it anyway. | A module-doc sentence each: cheaper now; the next change pays it. |
| Where moved code goes, for a model with private fields (`Mirror`, `SettingsState`, `TabBarCache`'s users) | — | **Child modules hold `impl` blocks** of the parent's type; a child sees its ancestor's private fields, so no field widens (the first pass's T14 ruling). | Accessors or `pub(super)` fields: more surface for a move, against the first pass's rule. |
| Importers' paths | — | **The parent re-exports** what its importers outside the folder name today (`pub(crate) use child::X`, as `mirror.rs` re-exports `layout::PaneRect`). Inside the folder, siblings import from the parent. A reviewer sees a cut as a folder-local diff. | Re-point every importer: dozens of `use` lines changed per cut, and the move no longer reads as a move. |
| `Flight`'s fields (`src/select_mode/queue.rs`) | `pub(super)`; `SelectMode` builds it with a struct literal and reads `deadline` (T12). | **`Flight::new(rows, view, deadline)` and `Flight::deadline()`**; the four fields become private. `Move` keeps its `pub(super)` fields: a plain value with no invariant, built by literal in one place. | Leave it: the one type in `select_mode/` whose fields a reader must check from outside stays open. |
| `app.rs` (578) and `select_mode.rs` (451) | Each says in its module doc why it stays. | **They stay.** Task 9 re-reads each reason against the file as it is then; a reason that has gone false becomes a cut in that task. | — |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh ui-structure-pass-2`. Never commit on `main`. Never base work
  on an unlanded branch.
- **A restructuring.** Every task is a move, but Task 10 (a constructor and a getter). A move changes no test body beyond
  paths (`use` lines, `super::` paths) and **leaves the `jetty-ui` test count unchanged**: count with
  `cargo test -p jetty-ui -- --list 2>/dev/null | grep -c ': test$'` before and after each task. A test that moves
  into a child module keeps its name; its path changes. A user-visible difference found on the way is first pinned by
  a test of today's behaviour and recorded as a ruling; a bug found becomes a new issue.
- TDD for a split: the failing check is `NONTEST` over ~400 before the cut. Show it, then cut. Task 10's failing check
  is the field-visibility grep it names.
- **The gate, per task:** `scripts/check.sh` green before the task's last commit. Report counts ("Passed: N,
  Failed: 0"), never "tests pass". If the keeper tests fail on a missing `target/debug/jetty-keeper.d`, that is #436:
  run `cargo build -p jetty-keeper-app` once and re-run. If `jetty-server-app`'s `take_over` tests fail with "no
  `jetty` beside the new server" or "the keeper runs" on a fresh worktree, that is #521: run
  `cargo build -p jetty-keeper-app -p jetty-client-app` once and re-run. A script test that fails under load and passes alone is
  #504: re-run it alone and report both.
- **The scans** in `src/layering.rs` pass after every commit (`cargo test -p jetty-ui layering`). **No `ClientApp`
  field gains a second writer file**: where a field is written on both sides of a seam, move the seam, or put the write
  behind a method in the file that owns it. The hard-coded scan paths (the struct in `app.rs`, `fn reset` in
  `app/session.rs`) do not move in this plan. A parent made by a cut names each child in its `//!` docs (the
  module-docs scan reads every file under `src/`, test-only ones too).
- A field never becomes `pub(crate)` or `pub(super)` to make a move compile: a child module holds the `impl` block, or
  a method is added (a ruling). Visibility of a moved item: `pub(super)` where only the parent and its other children
  use it; `pub(in crate::app)` (or the narrowest path) where the parent re-exports it to its own importers.
- **Doc links.** `check.sh` does not build docs, so a moved item's intra-doc links break silently. At the end of each
  task, run `RUSTDOCFLAGS='-D warnings' cargo doc --locked -p jetty-ui --no-deps --document-private-items 2>&1 | grep -c '^warning'`.
  It must not exceed what Task 0 recorded (16 at the first pass's landing).
- Standards: no `unwrap`/`expect` outside tests except documented invariants; nothing blocks the render loop; no
  per-frame allocation added; ADR-0006 vocabulary in every new file name and doc.
- Use Conventional Commits scoped by crate and stage by path: `refactor(jetty-ui): split <file> along <seam>`
  (`Refs #505`); test-only files take `test(jetty-ui): …`. The last cut's commit says `Refs #505`, not `Fixes`: the
  issue closes after landing (Task 11).
- The reviewer of a move reads `git diff main...HEAD --color-moved=dimmed-zebra`: code that only moved shows dimmed.
- Keep a ledger of rulings: each deviation, the reason, the cost if wrong. At the end, write it into this file as
  "## Ledger of rulings" and report it.

## Review Focus

1. **A scan that reads less after its cut.** `layering`'s scans assert minimum counts (`MIN_FILES`, "at least 30
   window files", "at least 60 `ClientApp` fields"). A child that calls the wrong walker, or a parent that drops a
   helper's test-code filter, passes while reading nothing new. *Task 1: each scan is shown failing once after the
   cut, by a deliberate violation, then restored.*
2. **A child module that widens a field.** A cut that compiles only after a field becomes `pub(super)` is a rule
   break. *Every task: `git diff main...HEAD | grep -E '^\+\s+pub(\([a-z: ]+\))? [a-z_]+:'` lists every field whose
   visibility a task wrote; each line is a ledger entry or goes.*
3. **A re-export that hides a second path.** The parent re-exports for its outside importers only; a re-export no
   importer uses is dead and goes. *Task 11: `cargo clippy` with `-D warnings` already fails on an unused import; the
   reviewer also reads each new `pub(crate) use`.*
4. **Test-only code leaking into a production child.** A `#[cfg(test)]` item that moved into a child must stay
   `#[cfg(test)]` there, or move into a `#[cfg(test)] mod` (as `conn`'s `Peer` does in Task 5). *The I/O scan and the
   hook scan pass; `cargo build -p jetty-ui` (not test) compiles with no dead-code warning.*

## Out of scope

- Files at or under ~400 lines: `key_tags.rs` (400), `upgrade.rs` (398), `overview/preview_state.rs` (398) and the
  rest. A file that one of this plan's destinations pushes past the line is this plan's (the destination is cut
  again or the seam moves).
- Functions over ~60 lines (§1.3's other half): a split here moves whole functions.
- `app.rs` and `select_mode.rs`, beyond Task 9's re-read and Task 10's two methods.
- The in-flight branches' own changes: their rulings stand. A name of theirs that this plan moves keeps its name.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts, the `jetty-ui` test
      count and the doc-build warning count in the ledger.
- [ ] **Which in-flight branches landed.** For each: `git log --oneline main | grep -E 'Fixes #503|Fixes #506|link|Server'`
      and the code markers: `git grep -n 'enum Link\b' crates/jetty-ui/src/app` (prints a line until the rename lands;
      after it, `git grep -n 'enum Server\b' crates/jetty-ui/src/app` does); `gh issue view 503 --json state` and
      `gh issue view 506 --json state`. Record which have landed. Each one that has not is a ledger line naming the
      files of this plan it touches (`git diff --stat main...<branch>` if the branch exists); Task 11's rebase reads it.
- [ ] **Re-measure:** the `NONTEST` command above. Record the table. A file now under ~400 drops out of its task, with a
      ruling. A `jetty-ui` file now past the line that is not in the table joins the task of its folder, or a new
      task before Task 11, with its seams read the same way.
- [ ] **Re-locate** the items each task names: for each task's file, run the outline below and compare it with the
      task's item list; record each difference as a ruling and adjust the task's seams before it starts.
      `awk '/^#\[cfg\(test\)\]$/{h=FNR;next} h&&/^(pub(\([a-z:_ ]+\))? )?mod [a-z_]+ *\{/{exit} {h=0} /^(pub(\([a-z:_ ]+\))? )?(const |async )?(fn|struct|enum|impl|const|static|type|trait|mod)[ !<]/{print FNR": "$0} /^    (pub(\([a-z:_ ]+\))? )?fn /{print FNR":     "substr($0,5)}' <file>`
- [ ] Record the scans' hard-coded paths: `grep -n '"app\|join("app\|src/app' crates/jetty-ui/src/layering.rs`
      (at `4e08fee0`: the `app.rs`/`app/` filters in the hook scan and the ratchet, and `src/app/session.rs` in the
      reset scan).

## Tasks 1 to 9: the splits

**The steps each split runs** (per file the task names):
- [ ] Run `NONTEST` on the file; expect it over ~400 (the check failing). If Task 0 found it under, record that and
      skip the file.
- [ ] Read the file's outline as it is now. Cut along the seams the task lists, or better ones the outline shows (a
      ruling). Record the new files and their `NONTEST` sizes in the ledger.
- [ ] Move with `git mv` where a whole file moves. After each file: `cargo test -p jetty-ui` (count unchanged),
      `cargo test -p jetty-ui layering`, the doc build, and `NONTEST` on every file touched (each under ~400).
- [ ] Run `scripts/check.sh`; record counts. Commit: `refactor(jetty-ui): split <file> along <seam>` (`Refs #505`),
      one commit per file cut.

Sizes below are estimates from `4e08fee0`'s line numbers; the moved items' docs travel with them.

### Task 1: `layering.rs` (1468, test-only)

- **The seams:** five scans share one token reader. The reader stays; each scan goes to a child with its finder and its
  tests. `layering.rs` is `#[cfg(test)] mod layering;` in `lib.rs`, so its children are test-only through it; they are
  declared plainly (`mod io;`), and `scan_crate`'s "a test-only module's children are test-only" rule already covers
  them.
- **Stays in `layering.rs`** (about 340): the module doc (each scan's paragraph moves to its child, and the parent
  names the children: `io`, `hooks`, `fields`, `reset`, `module_docs`); the token reader (`tokens`,
  `raw_string_len`, `string_len`, `char_len`); test-code removal (`without_test_code`, `skip_attributes`,
  `block_end`, `item_end`, `module_declared`); the crate walk (`Scan`, `scan`, `module_file`, `rust_files`,
  `scan_crate`). `scan` fills `Scan::found` through `io::banned_names`, which is `pub(super)`.
- **`layering/io.rs`** (about 320), the I/O scan: `BANNED`, `RENAMED`, `BANNED_GLOBS`, `MIN_FILES`, `banned`,
  `use_paths`, `banned_names`; tests `the_ui_names_no_file_or_process_io`, `the_matcher_finds_io_in_every_form`,
  `the_matcher_passes_the_uis_own_names`, `test_code_is_not_read` (it checks the reader through the banned names it
  finds).
- **`layering/hooks.rs`** (about 285), the hook scan: `TestCfg`, `test_cfg`, `implies_test`, `cfg_args`, `item_name`,
  `test_hooks_in_functions`; tests `production_functions_carry_no_test_hooks`,
  `the_hook_finder_sees_every_test_attribute_in_a_body`, `the_hook_finder_passes_whole_test_items`.
- **`layering/fields.rs`** (about 355), the field ratchet: `struct_fields`, `impl_bodies`, `place_end`, `assigns_at`,
  `assigned_fields`; tests `no_app_field_is_assigned_from_two_files`,
  `the_write_finder_reads_only_the_apps_impls`, `the_write_finder_tells_a_field_from_its_prefix`.
- **`layering/reset.rs`** (about 125), the reset scan: `fn_body`, `component_fields`; test
  `reset_names_no_component_field` (it reads `src/app/session.rs`; the path does not change). It imports
  `struct_fields`, `impl_bodies` and `assigned_fields` from `fields`, which makes them `pub(super)`.
- **`layering/module_docs.rs`** (about 55): `undocumented_modules`; test `the_module_docs_name_every_module`.
- **Review Focus 1, shown once after the cut:** for each of the five scans, a temporary violation makes its test fail
  with the right message: an `std::fs` import in a production file (I/O), a `cfg!(test)` in an `app/` function body
  (hooks), a second `ClientApp` field write in another `app/` file (ratchet), a component field named in `reset`
  (reset), an undocumented `mod` (module docs). Paste each failing line in the ledger; restore.
- **Commit:** `test(jetty-ui): the layering scans are child modules` (`Refs #505`).

### Task 2: `app/test_support.rs` (1032, test-only)

- **The seams** (#505: fixtures, frame helpers, pointer helpers). `app.rs` declares it `#[cfg(test)] mod
  test_support;`; the children are plain `mod`s. Their items are `pub(in crate::app)`, and the parent re-exports the
  free items its importers name (`pub(super) use frame::{FrameIn, shapes, callback_rects, button, text, window, shown,
  dialog_rect}`, `pub(super) use fakes::{FakeDesktop, FakeFiles, DesktopCall}`), so no test file's `use` line changes.
  Methods in a child's `impl ClientApp` are `pub(in crate::app)`.
- **Stays in `app/test_support.rs`** (about 350), the fixtures: the module doc's opening and the paragraphs on
  building and connecting (the frame and pointer paragraphs move to their children's docs), `AREA`, `CELL_PX`, the
  re-export of `mirror::test_views`, `ClientApp::{for_test, for_test_offline, for_test_connecting, keyboard_on_1,
  with_key_tap, show, relayout, add_term, open_panel, panel_rect, pane_rects}`, the port and connection helpers
  (`feed_settings`, `test_port`, `reload_file`, `peer`, `reconnect`, `await_connect`, `deliver`, `flush_worker`,
  `take_sent`, `catalogue_edit`, `take_saved`), and its `mod tests` (two tests).
- **`app/test_support/fakes.rs`** (about 200): `DesktopCall`, `FakeDesktop`, `FakeFiles`, `NoStore` with their trait
  impls.
- **`app/test_support/frame.rs`** (about 335): running a frame and reading its output: `input_at`, `EPOCH`,
  `frame_instant`, `test_eframe`, `At`, `FrameIn` and its `From<Vec<Event>>`, `settled_ctx`,
  `ClientApp::{frame, frame_then, run_pass, pass_with, pass, pass_in, hover, settle, show_dialog}`, and the output
  readers `window`, `shown`, `dialog_rect`, `shapes`, `callback_rects`, `text`, `button`.
- **`app/test_support/pointer.rs`** (about 100): `ClientApp::{press_button, press_with, press_button_with,
  release_with, press_at, release_at, release_button, lose_release, move_to, hover_with, click_dialog}`. Its doc
  carries the "each helper runs its frame a second after the last" and `lose_release` paragraphs.
- No field-ratchet risk: the ratchet and hook scans read non-test files only. If the link rename has landed, `peer`'s
  match names the new type; nothing else here depends on it.
- **Commit:** `test(jetty-ui): the test harness splits into fixtures, frames and pointer helpers` (`Refs #505`).

### Task 3: `tabs.rs` (982) and `tabs/drag.rs` (433)

- **`tabs.rs`.** Its tests are `tabs/tests.rs` (`use super::*`), and `tabs/drag.rs` imports `GAP`, `Placed`, `RADIUS`,
  `TAB_H`, `TabDrag`, `TabFace`, `draw_marker`, `drop_command`, `marker_slot`, `paint_tab_face` from `super`: the
  parent imports each moved item back (`use tab::{…}`), so both keep their paths.
  - **Stays** (about 245): the module doc, the constants, `TabDrag`, `TabBarResponse`, `TabBarModel`, `tab_bar`,
    `forget_lost_drag`, `drop_command`, `tab_message`, and the `mod` lines.
  - **`tabs/cache.rs`** (about 230), the bar's cache and what it measures: `TabBarCache` (both `impl`s: `refresh`,
    `prepare`), `branch_of`, `tab_key`, `font_hash`, `measure_font`, `tab_width`, `text_width`, `char_width`,
    `short_title_into`, `tab_rows_into` (`pub`; `lib.rs`'s doc names `tabs::tab_rows_into` and `tab_drag` calls it:
    the parent re-exports it).
  - **`tabs/styles.rs`** (about 210), Scroll and Wrap styles' rows: `draw_rows`, `Drawn`, `RowFn`, `scroll_row`,
    `WrapRows`, `wrap_rows`, `uncover`, `empty_space`.
  - **`tabs/tab.rs`** (about 300), one tab: `TabFace`, `TabInput`, `describe_tab`, `title_font`, `paint_tab_face`,
    `on_slot`, `click_command`, `tab_widget_id`, `visible_part`, `Placed`, `next_shape`, `place_tab`, `paint_tab`,
    `marker_slot`, `draw_marker`.
- **`tabs/drag.rs`** (433): **stays** `DragState` with its methods (`begin`, `reserve`, `finish`, `hold`, `awaited`,
  `paint_slot`: it writes `outline` and `dashes`), `Pending`, `Over`, `Bar`, `dragged_tab`, `drag_over`,
  `drop_or_slot`, `DASH`, `DASH_GAP`, `PENDING`. **`tabs/drag/shapes.rs`** (about 100), the shape helpers that keep no
  drag state: `move_tabs`, `offset_to_show`, `paint_floating`, `slot_color`, `rounded_outline`, `CORNER_STEPS`,
  `FLOAT_OPACITY`, `SLOT_FADE`.
- Two commits, `tabs.rs` first (its children change what `drag.rs` imports).

### Task 4: the settings: `app/settings_dialog/draw.rs` (726), `app/settings_dialog.rs` (467), `settings_state.rs` (508)

- **`app/settings_dialog/draw.rs`.** New siblings under `app/settings_dialog/` (beside `prompt`):
  - **Stays** (about 260): `SettingsOutcome`, `show_settings`, `body`, `sidebar`, `PillLook`, `pill`, the sidebar's
    and the frame's constants (`CAP`, `SIDEBAR_W`, `SIDEBAR_GAP`, `PILL_H`, `TITLE_PT`, `RADIUS`).
  - **`app/settings_dialog/page.rs`** (about 175), the right-hand page: `pane`, `page_note`, `scope_text`, `row`,
    `scope_pill`, `profiles_page`, with `ROW_PAD`, `ROW_GAP`, `DOT_W`, `DOT_R`, `SMALL_PT`, `PILL_PT`,
    `AMBER_ON_DARK`, `AMBER_ON_LIGHT`, `CONTROL_W`.
  - **`app/settings_dialog/controls.rs`** (about 310), one row's control: `control`, `text_value`, `toggle`,
    `segmented`, `drop_down`, `names`, `int_value`, `float_value`, `decimals`, `snap_float`, `snap_int`, with
    `TEXT_FIELD_WIDTH`, `DROP_W`, `SYSTEM_DEFAULT`, `FIRST_PROFILE`. `RADIUS` is shared with `pill`: it stays in
    `draw.rs` as `pub(super)`.
  - `app/settings_dialog/tests.rs` imports `super::draw::{SIDEBAR_GAP, SIDEBAR_W, snap_float, snap_int}`: the two
    snaps' path becomes `super::controls::…` (a path change).
- **`app/settings_dialog.rs`.** **Stays** (about 285): `SettingsDialog` and its `impl`, `NOT_CONNECTED_FOR_CONFIG`,
  and the `impl ClientApp` for opening, showing and applying (`open_settings`, `show_settings_dialog`,
  `settings_shown`, `on_settings_loaded`, `preview_settings`, `restore_settings`). **`app/settings_dialog/save.rs`**
  (about 190), the Save path: `WRITER_STOPPED`, `SAVE_BACKSTOP`, and `ClientApp::{save_settings, apply_file_reads,
  on_saved, writer_gone, save_failed}` (`apply_file_reads` stays `pub(in crate::app)`: `app.rs` calls it). Ratchet: at
  `4e08fee0` the Save path assigns no `ClientApp` field (`settings_shown`, which writes `bindings`, `new_shortcuts`
  and `chrome`, stays); the ratchet test confirms it.
- **`settings_state.rs`.** Children hold `impl SettingsState` blocks (its fields stay private).
  - **Stays** (about 300): the module doc, the catalogue keys (`FONT_SIZE`, `TAB_STYLE`, `TAB_POSITION`,
    `PANEL_WIDTH`, `PANEL_OPEN`; `reload` and `hold_pending` read them), `next_font_px`, `hold_pending`, `Shown`,
    `Preview`, `SettingsState` and its reading, port and reload methods.
  - **`settings_state/choices.rs`** (about 105), the menu's and the drag's choices: `FONT_MIN`, `FONT_MAX`,
    `zoom_target`, and `SettingsState::{save_key, zoom, set_font_px, save_font_size, choose_tab_style,
    choose_tab_position, set_panel_open_for_agents, drag_panel_width, end_panel_drag}`.
  - **`settings_state/save.rs`** (about 105), the dialog's pending Save: `PendingSave` and its `impl`, and
    `SettingsState::{save_now, hold, hold_save, without_save, is_saving, take_save, zoomed_since}`. The parent
    re-exports `PendingSave` (`app/settings_dialog.rs` imports it).
- Three commits, one per file.

### Task 5: `mirror.rs` (551) and `conn/mod.rs` (547)

- **`mirror.rs`.** Children hold `impl Mirror` blocks; `Mirror`'s fields stay private. Its inline tests test the whole
  mirror and stay, changing only paths.
  - **Stays** (about 350): `ViewChange`, `Mirror`, `shows_in_tab`, `in_view`, `active_tab`, and the methods for the
    workspace, terminals, Recently closed, the needs-you count, ratios, resizes, scroll fades and stopped previews.
  - **`mirror/statuses.rs`** (about 80), the terminals' statuses and busy flags: `StatusState`, and
    `Mirror::{is_busy, set_busy, statuses, seen_to_send}` plus the test-only `insert_status` and `clear_busy` (still
    under `#[cfg(test)]`).
  - **`mirror/panels.rs`** (about 65), the activity panels: `ActivityState`, and `Mirror::{activity_panel_open,
    activity_panels, activity_panel_mut, activity_panel_entry, toggle_activity_panel}`.
  - **`mirror/route.rs`** (about 60), where a screen update goes: `UpdateRoute`, `route`, and `Mirror::update_route`.
    The parent re-exports `UpdateRoute`.
- **`conn/mod.rs`.** Its `#![deny(clippy::wildcard_enum_match_arm)]` covers its children.
  - **Stays** (about 365): the module doc (its "# Modules" paragraph names the new children), `ConnState`,
    `Incoming`, `UiError`, `Connection` and its `impl`, `Drop`, `Repaint`, the re-exports.
  - **`conn/shared.rs`** (about 50), the state the threads and the handle share: `Shared` and its `impl`, `lock`.
    `threads.rs` keeps `use super::{…, Shared, lock}` through the parent's import.
  - **`conn/connect.rs`** (exists, 122) takes what a connect is asked: `Connect`, `ServerStart`, `ConnectRequest`
    (about 35); the parent re-exports them for `lib.rs` and `apps/client`. If `connect.rs` would pass ~400, they go
    to `conn/request.rs` instead (a ruling).
  - **`conn/peer.rs`** (about 100), the test end: `Peer`, its `impl`, `impl Close for Peer`, and the test-only
    `impl Connection { pair, peer }`. Declared `#[cfg(test)] mod peer;` with `#[cfg(test)] pub(crate) use peer::Peer;`
    (item-level `#[cfg(test)]` re-exports are allowed: the first pass's T8–T11 ruling). Each item loses its own
    `#[cfg(test)]`, now carried by the module.
- Two commits.

### Task 6: `app/link_worker.rs` (601), `links.rs` (483), `term_view.rs` (453)

- **`app/link_worker.rs`.** `app/link_worker/tests.rs` exists and uses `super::*`: the parent imports the moved items
  back.
  - **Stays** (about 180): the module doc, `Executor`, `ThreadExecutor`, `InlineExecutor`, `LinkWorker` and its
    `impl`.
  - **`app/link_worker/jobs.rs`** (about 180), what the window sends and gets back: `Open` (with `target`),
    `OpenFailure`, `Origin`, `Job` (with `supersedes`), `Reply` (with `not_run`), `is_web_url`, `prune_superseded`.
  - **`app/link_worker/worker_core.rs`** (about 245), running one job: `FACTS_TTL` (the worker's tests read it
    through the parent), `FACTS_PRUNE_AT`, `FACTS_CAP`, `WorkerCore` and its `impl`, `LoginEditor`. (Not `core.rs`: a module named `core`
    shadows the `core` crate in paths.)
- **`links.rs`.** **Stays** (about 300): `Hover`, `covers_pos`, `Pointer`, `Waiting`, `Answer`, `LinkState`,
  `update_drops_hover`. **`links/pill_text.rs`** (about 185), the pill's text and the escaping of all it shows:
  `PillText`, `MAX_SHOWN_CHARS`, `hidden_char`, `push_shown`, `shorten_home`, `open_failure_notice`,
  `not_for_desktop_notice`, `Opener`, `pill_text`. The parent re-exports the `pub(crate)` ones; the module doc's
  "plus the pill's text" sentence names the child.
- **`term_view.rs`** (`pub mod`: `benches/grid_apply.rs` names `jetty_ui::term_view::TermView`). **Stays** (about
  340): `TermView` and its `impl`, `copy_cell`, `blank_cell`, `grid_fit_delta`, `ResizeTracker`, `mod overlay`.
  **`term_view/positions.rs`** (about 115), the pure position helpers: `cell_pos`, `pos_at`, `cell_of`, `range_cells`,
  `sel_range`. The parent re-exports them `pub`, so `crate::term_view::{cell_of, range_cells, sel_range}` and the
  public path stay.
- Three commits.

### Task 7: `activity.rs` (451), `app/activity.rs` (493), `chrome.rs` (493)

- **`activity.rs`** (the model). Its `#![deny(clippy::wildcard_enum_match_arm)]` covers the child. **Stays** (about
  345): `Output`, `Row`, `OutputView`, `RowView`, `ActivityPanel`, `PanelOpen`, `has_agent`, `commands`,
  `commands_pill`. **`activity/row_text.rs`** (about 105), the text a row shows: `MAX_COMMAND_CHARS`, `RowText`,
  `row_text`, `running_duration`, `ended_duration`, `duration_text`, `long_duration`, `command_text`. The parent
  re-exports `RowText`, `row_text` and `running_duration` (`app/activity.rs` imports them; a module and a function
  may share a name, as `overview/row_text.rs` does).
- **`app/activity.rs`** (its glue). **Stays** (about 240): `RUNNING_TICK`, `PILL_MARGIN`, `PILL_PAD`, the `impl ClientApp`
  (`activity_message`, `activity_panel_open`, `activity_panel_item`, `toggle_activity_panel`, `draw_activity_pills`,
  `draw_activity_panels`), `pill_id` (`app/activity_tests.rs` imports it), `commands_pill_ui`, `panel_item`.
  **`app/activity/panel.rs`** (about 255), drawing one panel; no `impl ClientApp` moves: `PanelFrame`,
  `PanelOutcome`, `HEADER`, `OUTPUT_MAX_H`, `PAD`, `MARK_W`, `GAP`, `unix_ms_now`, `panel_ui`, `rows_ui`, `row_ui`, `output_ui`, `output_galley`, `paint_mark`.
- **`chrome.rs`.** **Stays** (about 215): the fonts (`MEDIUM`, `fonts`, `medium`, `install_fonts`) and the egui
  styles (`BODY_PT`, `BUTTON_PADDING`, `apply_style_to`, `menu_bar_style_to`, `switcher_style_to`,
  `popup_menu_style_to`, `MenuStyles`, `menu_styles`, `apply_style`, `menu_frame`, `bar_frame`).
  **`chrome/colors.rs`** (about 280), the colours derived from a scheme: `MIN_CONTRAST`, `FILL_HEADROOM`,
  `ChromeColors`, `mix`, `linear`, `luminance`, `contrast`, `ensure_contrast`, `lift_fills`, `color32`,
  `contrast32`, `chrome_colors`, `link_colors`. The parent re-exports every one its importers name (the crate imports
  `crate::chrome::ChromeColors` in dozens of files).
- Three commits.

### Task 8: `panes.rs` (404) and `menus/layout.rs` (404)

- **`panes.rs`.** **Stays** (about 325): separators (`GRAB`, `PANE_PAD`, `SCROLL_LANE`, `Separator`, `separators`,
  `walk`, `split_area`, `drag_ratio`, `nudge`, `innermost`) and a pane's split between its grid and its activity
  panel (`MIN_GRID_COLS` … `panel_width_at`). **`panes/ratios.rs`** (about 80): `RatioOverrides` and its `impl`,
  `RATIO_EPS`, `UNIT`. The parent re-exports `RatioOverrides` (`mirror.rs` holds one). The inline tests test both and
  stay.
- **`menus/layout.rs`.** **Stays** (about 245): `Item`, `List`, `Item::id`, the six menu tables, `layout`,
  `is_separator`, `build`, `from_spec`. **`menus/layout/lists.rs`** (about 160), the rows of the lists the window has:
  `list_entry` (`pub(super)`, called by `build`), `new_tab_rows`, `split_rows`, `move_pane_rows`, `tab_label`,
  `go_to_action`, `go_to_rows`, `closed_rows`, `switch_rows`, `move_tab_rows`, `move_choices`. `menus/tests.rs` names
  `layout::Item` and `layout::layout` only: unchanged.
- Two commits.

### Task 9: `app/dialogs.rs` (448), and the two files that stay

- **`app/dialogs.rs`** (decisions table). **`app/dialog.rs`** (about 140): `Confirmed`, `Dialog`,
  `From<crate::reopen::ReopenQuestion> for Dialog`, `PasteFrom`, `quit_all_dialog`. **Stays** in `app/dialogs.rs`
  (about 310): the `impl ClientApp` dispatcher (`quit_all`, `run_palette_target`, `show_palette`,
  `open_waiting_consent`, `open_held_dialog`, `show_held_dialog`, `show_paste_dialog`, `confirm_paste`,
  `open_waiting_dialog`, `show_own_frame_dialog`, `dialogs`). Its module doc drops "This file stays past 400 lines"
  and names `crate::app::dialog` for the type. `app.rs`'s `use dialogs::{Confirmed, Dialog, PasteFrom};` becomes
  `use dialog::…`, and its `//!` list names `dialog` (the module-docs scan). No `impl ClientApp` moves, so no ratchet
  risk. If #503's fix has landed and moved items here, Task 0's outline wins.
- **`app.rs`** (578) and **`select_mode.rs`** (451) stay. Read each module doc's reason against the file: `app.rs`'s
  module list and `ClientApp` struct (the ratchet reads both there) and `select_mode.rs`'s one state-machine `impl`.
  If a reason is false (for example, a group of `impl ClientApp` methods in `app.rs` that one model's glue file
  should hold), cut it here under the same rules, and record the ruling. Otherwise record "re-read, still true".
- One commit for the cut: `refactor(jetty-ui): Dialog and its types take their own file` (`Refs #505`).

## Task 10: `Flight` keeps its fields private

- **Files:** `crates/jetty-ui/src/select_mode/queue.rs`, `crates/jetty-ui/src/select_mode.rs`.
- **Requirement:** `Flight::new(rows: i32, v: &SelectView<'_>, deadline: f64) -> Self` takes the viewport's first row
  start and display offset from `v`; `Flight::deadline(&self) -> f64` reads the deadline. `SelectMode` builds a flight
  with `Flight::new(rows, v, now + SETTLE_SECS)` and reads `f.deadline()` (in `deadline` and `settle`). The four fields
  (`rows`, `top`, `viewport_offset`, `deadline`) lose `pub(super)`. `settled` keeps its visibility. `Move` is not
  changed (decisions table).
- **Tests:** no new test; the test count is unchanged. The select-mode tests that scroll past the top and let a scroll
  expire (`git grep -n 'deadline\|Scroll(' crates/jetty-ui/src/select_mode*`) pin the behaviour.
- [ ] The failing check: `awk '/^pub\(super\) struct Flight/,/^}/' crates/jetty-ui/src/select_mode/queue.rs | grep -c 'pub(super) [a-z_]*:'`
      prints 4.
- [ ] Add the two methods; switch the literal and the two reads; make the fields private. The check prints 0.
- [ ] `cargo test -p jetty-ui` (count unchanged), the doc build, `scripts/check.sh` (counts). Commit:
      `refactor(jetty-ui): Flight is built by Flight::new and keeps its fields private` (`Refs #505`).

## Task 11: Close the plan

- [ ] **Whole-branch review.** Dispatch one reviewer over `git diff main...HEAD --color-moved=dimmed-zebra` with this
      plan, #505 and the first pass's ledger. It checks: every hunk that is not dimmed is a path, a `mod`/`use` line, a
      `//!` list, a visibility on a moved item, a re-export, or Task 10; Review Focus 1 to 4; each new file's name
      follows `lib.rs`'s model-and-glue rule and ADR-0006. Fix what it finds (minor items inside this plan's scope) and
      record each in the ledger.
- [ ] `git tag backup/ui-structure-pass-2-pre-rebase HEAD`, then `git -c rerere.enabled=false rebase main`. List the
      files both sides changed (`git diff --name-only <old-base>..main -- crates/jetty-ui apps/client tests/e2e`) and
      re-read each: an in-flight branch (the link rename, #503, #506) may have edited a file this plan cut; carry its
      change into the moved code. Rebuild. Run `scripts/check.sh` and record every count, the `jetty-ui` test count
      beside Task 0's, and the doc build's warning count.
- [ ] **Done-when table:** run `NONTEST` over every file in this plan's table (with their new paths) and every file
      the splits created. Each is under ~400, or carries its reason in its module doc (`app.rs`, `select_mode.rs`).
      Record the table. Run Task 10's check (0). A `jetty-ui` file past ~400 that this plan did not take (one that grew
      on `main` meanwhile) goes on a new issue with its count and the seams seen.
- [ ] Write "## Ledger of rulings" into this file and commit it
      (`docs(plans): the ui structure pass 2's ledger of rulings`, `Refs #505`).
- [ ] Land: run `scripts/land.sh` from the worktree and record the `land: LANDED <sha> on main` line. Remove the
      worktree and the branch, and the backup tag.
- [ ] **After landing:** comment on #505 with the sha and the done-when table
      (`gh issue comment 505 --body "Landed in <sha>. …"`), then close it (`gh issue close 505`) and confirm
      (`gh issue view 505 --json state`). Add the landed sha to this plan's row in
      `docs/superpowers/plans/2026-12-09-review-00-roadmap.md` only if the roadmap records shas (it does not at
      `4e08fee0`; then leave it).

## Ledger of rulings

Executed 2026-12-13 (base main 296140ad; rebased onto main e135af89 before landing). Each ruling: what, why, cost if
wrong. Gate at the start: scripts 213 passed, cargo 5415 passed, 0 failed; `jetty-ui` 1500 tests; 16 doc warnings. Gate
before landing: scripts 230 passed, cargo 5516 passed, 0 failed; `jetty-ui` 1573 tests (main 1573); 16 doc warnings
(main's 16). Follow-up filed: an issue for `app/windows.rs` (431, grew on `main`); `app/raise.rs` (429) is #545's.

- R0: the link rename (782de38f), #503 (dbaf667f) and #506 (7ed4a973) had all landed before the branch. Four files had
  crossed the line on `main` since 4e08fee0 (`upgrade.rs` 438, `app/keys.rs` 414, `app/pointer.rs` 413,
  `overview/preview_state.rs` 406); they became Task 9b. The plan's doc grep (`grep -c '^warning'` under `-D warnings`)
  always prints 0, so each task counted `^error` lines instead (16 = the 16 warnings without `-D`).
- The struct stays, its `impl` moves (T3-1, T5-1, T6-1, T7-1). A parent cannot see a child's private fields. So when a
  parent builds a struct by literal, or the parent or a test reads its fields, the struct's definition stays in the
  parent and its `impl` blocks and free functions move: `TabBarCache`, `TabFace`, `TabInput`, `Placed`, `Drawn`
  (`tabs.rs`); `StatusState`, `ActivityState` (`mirror.rs`); `Shared` (`conn/mod.rs`); `WorkerCore`, `LoginEditor`
  (`app/link_worker.rs`; Task 6 first moved it and changed a test line, and its review undid that); `PanelFrame`,
  `PanelOutcome` (`app/activity.rs`). Cost: parents nearer the line than the plan's estimates.
- Methods added instead of widening: `PendingSave::mark_read_applied` (T4-1, `reload`'s write of `read_applied`), and
  Task 10's `Flight::new`/`Flight::deadline`. The five fake-desktop fields went from `pub(super)` in `app::test_support`
  to `pub(in crate::app)`, the same reach (T2-2).
- Re-exports only where an importer outside the folder names the item. `tab_rows_into`'s is `#[cfg(test)]`, because its
  one outside caller is `tab_drag`'s tests (T3-2); a doc link to it became plain text. `RowText` is not re-exported
  (T7-2). Test paths that changed: `super::super::save::WRITER_STOPPED` (T4-2), `route::route` (T5-2),
  `drag::shapes::slot_color`, and a full `crate::…::drop_down::` path in `settings_dialog/tests/drop_down.rs`.
- T1: `reset.rs` imports `place_end` and `assigns_at` (what it calls) from `fields`, not the three the plan named. No
  scan excludes `layering.rs` by path. Each scan was shown failing once after the cut on a deliberate violation.
- T2: the harness's grown items: `SavesTo`, `saves_to_channel` and `saved_states` → fakes; the store-contract test →
  fakes' tests; `close_a_dialog_over` → pointer.
- T6: the relaunch items added since the plan (`UpgradeHandle`, `Held`, `HeldJobs`, the executors) stay with the parent.
  What the window sends goes to `jobs`, and running one job goes to `worker_core`.
- T7: the Jetty-mode colours go to `chrome/colors.rs`.
- R9: `app.rs` (599 after the cut; 622 after the rebase) and `select_mode.rs` were re-read, and their reasons are still
  true. `app.rs`'s `impl ClientApp` holds small cross-cutting helpers, not one model's glue. `select_mode.rs` is one
  state machine.
- R9b: `upgrade/new_window.rs` (the offer, the run, the banner); `app/keys/focus.rs` (moving focus, cycling tabs, the
  resize nudge); `app/pointer/hit.rs`; `overview/preview_state/typing.rs`. A review renamed `new_window` to `takeover`.
  The rename was reverted (R9b-F): the model half shares its glue's name, `app/upgrade/new_window.rs` (paired with
  `old_window.rs`). The two commits net to nothing. Renaming both halves away from "new window" is separate work.
- R11: the branch was rebased before the whole-branch review, so that the review read what lands. Main moved 78
  commits, then 3 more, and each commit was build-checked after the rebase. Main's `app/activity/rows_tests.rs` →
  `app/activity/panel/rows_tests.rs`. Main made `conn::Peer` production for the benches, so `conn/peer.rs` is not
  `#[cfg(test)]`; `end` and `Connection::peer` are. Main's drop-down helpers pushed `settings_dialog/controls.rs` (this
  plan's destination) to 445, so Task 11a cut it again (`settings_dialog/drop_down.rs`). The whole-branch review found
  two doc lines the moves had dropped (`int_value`, `move_tabs`); both are restored.

Done-when table (`NONTEST` after the rebase). Plan files: `layering` 335, `app/test_support` 286, `tabs` 346,
`app/settings_dialog/draw` 225, `app/link_worker` 284, `mirror` 394, `conn/mod` 381, `settings_state` 312, `chrome` 239,
`app/activity` 246, `links` 303, `app/settings_dialog` 280, `term_view` 338, `activity` 359, `app/dialogs` 316,
`tabs/drag` 331, `panes` 318, `menus/layout` 259, `upgrade` 318, `app/keys` 355, `app/pointer` 337,
`overview/preview_state` 295. These stay past the line, with the reason in their module doc: `app.rs` 622 and
`select_mode.rs` 446. Files the cuts created: `layering/{io 332, hooks 294, fields 361, reset 133, module_docs 66}`,
`app/test_support/{fakes 269, frame 382, pointer 151}`, `tabs/{cache 226, styles 197, tab 257}`, `tabs/drag/shapes` 114,
`app/settings_dialog/{page 214, controls 268, drop_down 183, save 204}`, `settings_state/{choices 105, save 122}`,
`mirror/{statuses 66, panels 64, route 68}`, `conn/{shared 48, peer 116}`, `app/link_worker/{jobs 302,
worker_core 265}`, `links/pill_text` 193, `term_view/positions` 127, `activity/row_text` 102, `app/activity/panel` 244,
`chrome/colors` 392, `panes/ratios` 96, `menus/layout/lists` 178, `app/dialog` 139, `upgrade/new_window` 131,
`app/keys/focus` 70, `app/pointer/hit` 90, `overview/preview_state/typing` 122. Task 10's check prints 0.
