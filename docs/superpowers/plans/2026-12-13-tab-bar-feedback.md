# Tab Bar Feedback Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The tab bar takes a shade lighter than the terminal on dark schemes and clearly darker on light ones (shared
by the settings pane and the Overview sheet); resting tabs get quieter borders; the active tab takes the terminal's
colour; the workspace picker becomes a tab-height raised button that wrapped rows run under; `+`/`▾` become one split
control; tab tooltips stop wrapping into tall columns.

**Architecture:** Retune ADR-0058's role table in `crates/jetty-ui/src/chrome/roles.rs` (per-polarity steps, a small
own-fill gap for the resting tab edge, new picker, selection and pill roles); thread the picker into the tab rows'
layout as a first-row lead; merge the two new-tab widgets; give each tab tooltip kind its own popup id.

**Tech Stack:** Rust, egui 0.38 (check `Cargo.lock`), `jetty-ui`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-tab-bar-feedback-design.md` (owner-approved 2026-12-13). Read it before
Task 1: it holds the calibration table (Goal 1), the session's calls and the consequences this plan does not repeat.
Background: `docs/adr/0058-the-chromes-colours-are-perceptual-roles.md`.

## Global Constraints

- `jetty-ui` only; no new dependency; `cargo deny check` stays clean.
- Colours are computed once per scheme change (`chrome_colors`), never per frame; no per-frame allocation.
- Chrome text keeps WCAG ≥ 4.5 (`MIN_CONTRAST`) on every fill it is drawn on.
- No lines between areas; borders only around controls (product spec §7.10). The `+`/`▾` divider is inside a control.
- Nothing moves on a state change: hover and open change colour only.
- Every guarantee holds on every `jetty_config::SCHEME_NAMES` scheme and the synthetic extremes `#000000`, `#ffffff`,
  `#808080`, `#999999`, `#ff0000`, `#0000ff`, and the property tests' 256 greys.
- `scripts/check.sh` passes before every commit. Conventional Commits scoped by crate.
- Domain vocabulary: window, workspace, tab, terminal, session, context (ADR-0006).
- Keep a ledger of rulings at the end of this plan (deviation, reason, cost if wrong); report it when done.

## Review Focus

1. **A long workspace name.** The picker's width follows its name up to a cap (`PICKER_MAX_W`, 220 points), past
   which the name ends in "…"; a rename re-splits the rows once, and hover/open never change the width.
   Test: Task 3, `a_long_workspace_name_is_capped`.
2. **A window too narrow for the picker and a tab.** Row one then holds only the picker and the first tab goes to row
   two; nothing overlaps. Test: Task 3, `a_narrow_bar_puts_the_first_tab_on_row_two`.
3. **Switching window mode live** (`window` ↔ `single` in the settings preview). The first-row inset appears and
   disappears and the rows re-split that frame. Test: Task 3, `the_lead_appears_and_rows_resplit`.
4. **A status message longer than the tooltip width** wraps at `spacing.tooltip_width`, never narrower, whatever kind
   showed before. Test: Task 1, `a_long_status_message_wraps_at_the_tooltip_width`.
5. **The Overview's selection after the tab retune.** A selected header and a selected row off a card keep today's
   colour (the new selection role), on every scheme. Test: Task 2, `the_overview_selection_keeps_its_colour`.

---

### Task 1: Tab tooltips keep their width

**Files:**
- Modify: `crates/jetty-ui/src/tabs/tab.rs` (`describe_tab`)
- Test: `crates/jetty-ui/src/tabs/tests.rs`

**Interfaces:**
- Produces: nothing new outside `tab.rs`. Each tooltip kind (`Pointed::Status`, `Pointed::Repo`, elsewhere) shows
  through its own popup id: `egui::Tooltip::for_enabled(resp)` with an id derived from `resp.id.with(kind)` (check the
  0.38 `Tooltip`/`Popup` API for setting the id; if none, `egui::containers::popup::Popup::from_response(..).id(..)`
  with `PopupKind::Tooltip`, `gap(4.0)` and `width(tooltip_width)` as `Tooltip::for_widget` builds it).

- [ ] **Step 1: Write the failing tests** (state: `HeadlessUi` frames over a tab bar, as the existing
  `hovering_a_marker_names_it` builds it):
  - `moving_from_the_status_marker_to_the_title_keeps_the_tooltip_wide`: a tab with a cut title of 60 characters and
    status `Done`; frame 1..k pointer on the status slot until its tooltip shows; then pointer on the title until the
    elsewhere tooltip shows; assert the title galley in the tooltip has the same row count as in a fresh run where the
    pointer goes to the title first (1 row when it fits `tooltip_width`).
  - `a_long_status_message_wraps_at_the_tooltip_width`: status `NeedsYou` with a 300-character message; pointer on the
    title first (short tooltip), then on the status slot; assert the status galley's width is within 1 point of
    `tooltip_width` minus the popup frame's margins, not the earlier tooltip's width.
- [ ] **Step 2:** `cargo test -p jetty-ui tooltip` — FAIL (the first test shows more rows on the second path).
- [ ] **Step 3:** Implement the per-kind ids in `describe_tab`.
- [ ] **Step 4:** `cargo test -p jetty-ui tabs` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `fix(jetty-ui): a tab's tooltips keep their own width`.

### Task 2: The bar shade, the tab roles and the picker roles

One compile unit: the role table, `ChromeColors`, and every painter that reads a role whose meaning changes.

**Files:**
- Modify: `crates/jetty-ui/src/chrome/roles.rs` (and `roles/headroom.rs` if the fold needs it), `chrome/colors.rs`,
  `chrome/colors/tests.rs`
- Modify (repoint to the new selection and pill roles): `overview/card.rs` (selected header), `overview/rows/paint.rs`
  (selected row off a card), `app/activity.rs` (the "N commands" pill). `app/tab_markers.rs`'s sample tab keeps using
  the tab painter (it follows the new resting tab).
- Modify: `tabs/tab.rs` (the active tab paints `tab_active` — now the terminal's colour — with `tab_active_edge`)

**Interfaces:**
- Consumes: ADR-0058's engine (`Move`, `Spec`, `apart`, per-role `gap`, `light` scale, `settle`, the text guards).
- Produces, as `ChromeColors` fields (`Color32`):
  - `well`: keeps its name; now the bar shade (dark +0.045, light −0.10 from the terminal).
  - `menu_bar` (dark +0.08), `popup` (dark ≈ +0.08; light unchanged), `tab`, `tab_hover`, `tab_active` (= the
    terminal background on every scheme), `tab_edge`, `tab_hover_edge`, `tab_active_edge` at the spec's Goal 1 values.
  - New: `picker`, `picker_hover`, `picker_edge` (the workspace picker); `selection` (today's `tab_active` value, for
    the Overview's selected header and rows); `pill`, `pill_hover` (today's `tab`/`tab_hover` values, for the activity
    panel's pill).
- A role's step may differ in sign by polarity: add a light-scheme step to `Spec` (e.g. `step` for dark, `light_step:
  Option<f32>`), rather than a negative `light` scale.
- The resting tab edge keeps `MIN_EDGE_GAP` from `well` but only `QUIET_EDGE_GAP` (start at 0.02; record the final
  value in the ledger) from `tab`; extend the edge spec so its gap can differ per neighbour.

- [ ] **Step 1: Write the failing tests** in `chrome/colors/tests.rs`, over every bundled scheme, the extremes and,
  where the existing tests do, the 256 greys:
  - `calibration_matches_the_mockups`: replace the rows for menu bar, tab bar (well), settings pane (well), Overview
    sheet (well), tab at rest, tab edge, active tab, active tab edge and dialog fill (popup) with Goal 1's values
    (tolerance unchanged, 0.025); add rows for the picker fill and edge (on Tomorrow, white: picker 0.000 per the
    spec's call). Rows for roles this pass does not touch stay as they are.
  - `the_bar_shade_follows_the_polarity`: `lightness(well) > lightness(bg) + MIN_SURFACE_GAP` on dark schemes where
    there is room, `< lightness(bg) − MIN_SURFACE_GAP` on light ones.
  - `the_active_tab_is_the_terminal`: `tab_active == color32(scheme.background)` on every scheme.
  - Pairs added to `surface_pairs`: `menu_bar/well`, `tab/well`, `tab_active/well`, `picker/well`, `picker/tab`,
    `popup/well` (the settings pane in its dialog), `selection/card`, `pill/menu_bar`.
  - Pairs added to `edge_pairs`: `tab_edge/well` at `MIN_EDGE_GAP`; new `quiet_edge_pairs`: `tab_edge/tab` at
    `QUIET_EDGE_GAP`; `picker_edge/picker`, `picker_edge/well` at `MIN_EDGE_GAP`.
  - Text: `text` and `strong` on `picker`, `picker_hover`, `selection`, `pill`, `pill_hover`, and on the new `well`,
    `popup`, `menu_bar`, `tab`, `tab_active` (≥ 4.5) in `text_matrix`.
  - `the_overview_selection_keeps_its_colour` (Review Focus 5): `selection` equals the pre-change `tab_active` for
    crisp-dark and crisp-light (pin the two hex values read from `main` before the change).
  - Re-pin `the_text_roles_are_pinned_on_four_schemes` only where the menu bar's move changes a guarded colour; list
    each changed hex in the ledger.
- [ ] **Step 2:** `cargo test -p jetty-ui chrome` — FAIL (new fields missing: the compile error is the failure).
- [ ] **Step 3:** Implement the table changes and fields; repoint the Overview selection and the activity pill.
- [ ] **Step 4:** `cargo test -p jetty-ui` — Passed: N, Failed: 0. Existing look tests that pinned an old value of a
  retuned role are updated with one ledger line each; a broken guarantee is fixed in the roles, not the test.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): the tab bar's shade follows the polarity and the active tab is the terminal`.

### Task 3: The workspace picker and wrapping under it

**Files:**
- Modify: `crates/jetty-ui/src/workspaces.rs` (`workspace_switcher`), `crates/jetty-ui/src/chrome.rs`
  (`switcher_style_to`), `crates/jetty-ui/src/tabs.rs` (`TabBarModel`, `tab_bar`), `tabs/cache.rs` (`tab_rows_into`),
  `tabs/styles.rs` (`wrap_rows`, `scroll_row`), `crates/jetty-ui/src/app/chrome.rs` (`draw_tab_panel`)
- Test: `tabs/tests.rs`, `workspaces.rs` tests, `app/chrome.rs` tests

**Interfaces:**
- Consumes: Task 2's `picker`, `picker_hover`, `picker_edge`.
- Produces:
  - `pub struct BarLead<'a> { pub width: f32, pub draw: &'a mut dyn FnMut(&mut Ui, Rect) }` in `tabs.rs`, and
    `TabBarModel.lead: Option<BarLead<'a>>`-style plumbing (a field or a `tab_bar` parameter; builder's choice, one
    of the two). `tab_bar` draws the lead at the start of row one (wrap style: inside the rows' scroll area, so it
    scrolls with row one; scroll style: before the scrolling row, not scrolled).
  - `tab_rows_into(widths, available, last, first_inset: f32, style, order, rows)`: row one's room is
    `available − first_inset`; later rows get `available`.
  - `pub fn workspace_switcher_width(ui: &Ui, name: &str) -> f32` in `workspaces.rs` (glyph + name + `▾` + padding,
    capped at `PICKER_MAX_W` = 220.0), and `workspace_switcher` drawing into a given rect: height `TAB_H`, corner
    radius `PICKER_RADIUS` = 4.0, fill/edge from the picker roles, a workspace glyph (one symbol the bundled fonts
    have; check with the font's coverage) then the name in Inter Medium (the chrome's semibold) then `▾`; a cut name
    ends in "…".
  - `draw_tab_panel` passes the lead in `single`/`switcher` modes and no lead in `window` mode; the separate
    `horizontal_top` column goes.

- [ ] **Step 1: Write the failing tests:**
  - `the_picker_is_a_tab_high`: picker response height == `TAB_H`.
  - `the_picker_rests_raised_and_bordered`: a filled rect in `picker` with a 1-point stroke in `picker_edge`, corner
    radius 4.
  - `wrapped_rows_start_under_the_picker`: wrap style, a lead of width 160 and enough tabs for three rows; row one's
    first tab starts at `lead width + GAP` from the bar's content left; rows two and three start at the content left.
  - `without_a_lead_the_rows_are_unchanged`: `window` mode; the row split equals `tab_rows_into` with `first_inset`
    0 (the pre-change split).
  - `a_long_workspace_name_is_capped` (Review Focus 1): a 120-character name; `workspace_switcher_width` ==
    `PICKER_MAX_W`; the painted name ends in "…"; hovering and opening the picker leave its rect unchanged.
  - `a_narrow_bar_puts_the_first_tab_on_row_two` (Review Focus 2): available = lead width + half a tab; row one
    holds no tab; no two rects overlap.
  - `the_lead_appears_and_rows_resplit` (Review Focus 3): same tabs, frame 1 without a lead, frame 2 with; frame 2's
    row one ends earlier by the lead's width (or the row count grows), with no frame in between.
- [ ] **Step 2:** `cargo test -p jetty-ui tabs workspaces` — FAIL.
- [ ] **Step 3:** Implement. Drag and drop: the lead is not a drop target; a drop in the lead's area lands before the
  first tab (check `tab_drag::insert_index` against the new row origins).
- [ ] **Step 4:** `cargo test -p jetty-ui` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): the workspace picker is a tab-high button and wrapped rows run under it`.

### Task 4: One `+`/`▾` control

**Files:**
- Modify: `crates/jetty-ui/src/new_button.rs` (merge `new_button` and `pinned_new_buttons`), `tabs/styles.rs`
- Test: `new_button.rs` tests, `tabs/tests.rs`

**Interfaces:**
- Consumes: Task 2's `tab`, `tab_hover`, `tab_edge` (the control dresses like a resting tab).
- Produces: `pub fn new_tab_control(ui, profiles, shortcuts, facts, colors, label: NewLabel) -> Option<Command>` with
  `pub enum NewLabel { Glyph, Text }` (wrap style passes `Glyph`: a bare `+`; scroll style passes `Text`: "+ New").
  One shape: height `TAB_H`, radius `RADIUS`, fill `tab` (the half under the pointer `tab_hover`), 1-point `tab_edge`
  stroke, a divider inside between the halves, inset `DIVIDER_INSET` from top and bottom, in `tab_edge`.
  `button_width(ui)` and `PINNED_W` report the merged widths for the layout code.

- [ ] **Step 1: Write the failing tests:**
  - `the_new_tab_control_is_one_shape`: one filled rect of height `TAB_H` with one 1-point stroke, and one divider
    segment inside it, in both labels.
  - `a_click_on_the_plus_half_opens_a_tab_and_on_the_arrow_half_opens_the_list`, for both labels.
  - `only_the_half_under_the_pointer_lights`: pointer on `▾`: the `+` half's fill is `tab`, the `▾` half's
    `tab_hover`.
  - Existing tests that find "+ New" or the pinned square by shape are updated to the merged control (ledger line).
- [ ] **Step 2:** `cargo test -p jetty-ui new_button tabs` — FAIL.
- [ ] **Step 3:** Implement; both tab styles call `new_tab_control`.
- [ ] **Step 4:** `cargo test -p jetty-ui` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): one split control opens a tab or lists the profiles`.

### Task 5: Docs, the owner's look check, and closing

**Files:**
- Modify: `docs/superpowers/specs/2026-12-04-agent-terminal-design.md` §7.10 (the bar shade replaces "one recessed
  depth"; the active tab is the terminal's colour; the picker; the split control; quiet resting borders)
- Modify: `docs/adr/0058-the-chromes-colours-are-perceptual-roles.md` (a `## Revisions` entry dated 2026-12-13 quoting
  the replaced "One recessed depth" bullet verbatim and why; `Status:` gains `; revised 2026-12-13`)
- Modify: `docs/user/` where the tab bar, picker or `+ New` are described (`grep -rln "switcher\|+ New\|tab bar" docs/user`)
- Modify: module docs that describe the old look (`workspaces.rs` "framed button … as `+ New` is",
  `app/chrome.rs` "wrapped rows stay to its right", `new_button.rs` "Wrap style's pinned buttons")

- [ ] **Step 1:** Update the docs; `git grep -n "wrapped rows stay to its right\|one recessed depth\|pinned buttons, side by side"` returns no stale hit.
- [ ] **Step 2: Screenshots for the owner.** Build release binaries into a separate target dir. Run each sandboxed
  client (temp `XDG_RUNTIME_DIR` 0700, `XDG_STATE_HOME`, `XDG_CONFIG_HOME` with `[colors] scheme`,
  `[workspaces] window_mode = "single"` and a `[[profiles]]` entry whose `cwd` is a git repo) on a **private Xvfb
  display**, never `:0` (a window there takes focus and catches the owner's typing): `Xvfb :97` with lavapipe
  (`WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`), `DISPLAY=:97`, `--screenshot FILE
  MS` with absolute paths. Per scheme: eight `--debug-action new_tab` (wrapped rows under the picker), then
  `open_overview`, then `open_settings` (the workspace persists between runs on the same sandbox). Stop only servers
  whose `/proc/<pid>/environ` holds the sandbox's `XDG_RUNTIME_DIR`. Hand the owner the paths; their verdict goes in
  the ledger.
- [ ] **Step 3:** `scripts/check.sh` — report its counts.
- [ ] **Step 4:** Rebase onto `main`, rebuild, re-run the gate; retire this plan and the spec
  (`docs/rules/process/specs-and-plans.md` "Retiring"); land with `scripts/land.sh`; remove the worktree and branch.

---

## Ledger of rulings

(The executing session fills this in.)
