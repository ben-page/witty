# UI Contrast Pass Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The chrome's colours become perceptual (OKLCH) roles derived from the colour scheme; controls get borders;
tabs show status left, an always-visible ×, and a repo dot or underline; markers get tooltips and a legend;
chrome scroll areas show their bars at rest; the settings pane and Overview become recessed wells.

**Architecture:** A pure OKLab module and a role table in `jetty-ui`'s `chrome` module compute `ChromeColors` once per
scheme (as today); every painter reads roles from `ChromeColors`, never mixes colours itself. One new setting
(`tabs.repo_marker`) in `jetty-config`. One new command (Tab markers) shown as a `dialog_frame` dialog.

**Tech Stack:** Rust, egui 0.38 (check `Cargo.lock`), `jetty-config`, `jetty-ui`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-ui-contrast-pass-design.md` (approved by the owner 2026-12-13). Read it
before Task 1; it holds the calibration table, the role assignments and the owner's rulings this plan does not repeat.

## Global Constraints

- No new dependency; `cargo deny check` stays clean.
- Colours are computed once per scheme change (`chrome_colors`), never per frame; no per-frame allocation.
- Chrome text keeps WCAG contrast ≥ 4.5 (`MIN_CONTRAST`) on every fill it is drawn on.
- No lines between areas (menu bar, tab bar, panes, dialog regions); borders only around controls. The activity
  panel's edge line, split separators and the dragged tab's drop outline stay (product spec §7.10).
- Nothing moves on a state change: the status slot is reserved on every tab; the × is always there.
- Bundled schemes: every name in `jetty_config::SCHEME_NAMES`. Synthetic extremes: `#000000`, `#ffffff`,
  `#808080`, `#999999`, `#ff0000`, `#0000ff` backgrounds (foreground: whichever of white/black contrasts more).
- `scripts/check.sh` passes before every commit. Conventional Commits scoped by crate.
- Domain vocabulary: window, workspace, tab, terminal, session, context (ADR-0006).
- Keep a ledger of rulings at the end of this plan (deviations, reason, cost if wrong); report it when done.

## Review Focus

1. **Extreme and tinted backgrounds.** Pure white, pure black, mid grey and saturated red/blue backgrounds must give
   finite colours (no NaN from a cube root of a negative), every adjacent pair at its minimum gap, and text ≥ 4.5.
   Test: Task 2, `roles_hold_on_synthetic_extremes`.
2. **Changing the repo marker live.** The settings dialog previews `tabs.repo_marker`; the tab width cache must
   re-measure when it changes, or tabs overlap or leave gaps. Test: Task 4, `changing_the_repo_marker_remeasures_tabs`.
3. **The × on a partly visible tab.** In scroll mode a tab can be cut by the bar's edge or the pinned buttons; a
   click on the covered part of its × must not close it. Test: Task 4, `a_covered_close_button_does_not_close`.
4. **An accent the scheme cannot supply.** A scheme whose blues sit on its background must still give an accent that
   shows on its surface and text that reads on it. Test: Task 2, `the_accent_reads_when_the_blues_are_the_background`.
5. **Bars that come and go.** A scroll area whose content fits shows no bar; the tab bar's height does not change
   when a tab is added in scroll mode. Test: Task 6, `a_fitting_list_shows_no_bar` and
   `the_tab_bar_keeps_its_height_when_a_tab_overflows`.

---

### Task 1: OKLab conversion

**Files:**
- Create: `crates/jetty-ui/src/chrome/oklab.rs`
- Modify: `crates/jetty-ui/src/chrome.rs` (declare `mod oklab;`)

**Interfaces:**
- Produces (crate-private, `crate::chrome::oklab`):
  - `pub(crate) struct Oklab { pub l: f32, pub a: f32, pub b: f32 }` (`Clone, Copy, Debug, PartialEq`)
  - `pub(crate) fn to_oklab(c: Rgb) -> Oklab`
  - `pub(crate) fn from_oklab(c: Oklab) -> Rgb` — out-of-gamut channels clamped to 0..=255, never NaN
  - `pub(crate) fn lightness(c: Rgb) -> f32`
  - `pub(crate) fn shift(c: Rgb, dl: f32, chroma: f32) -> Rgb` — `c` with lightness `l + dl` (clamped to 0..=1) and
    `a`, `b` scaled by `chroma` (1.0 keeps the hue's chroma, 0.0 is grey)

- [ ] **Step 1: Write the failing tests** in `oklab.rs`'s test module:

```rust
#[test]
fn reference_values() {
    let near = |x: f32, y: f32| (x - y).abs() < 0.001;
    assert!(near(lightness(Rgb(255, 255, 255)), 1.0));
    assert!(near(lightness(Rgb(0, 0, 0)), 0.0));
    assert!(near(lightness(Rgb(0x80, 0x80, 0x80)), 0.5999));
    let red = to_oklab(Rgb(255, 0, 0));
    assert!(near(red.l, 0.6280) && near(red.a, 0.2249) && near(red.b, 0.1258));
    let blue = to_oklab(Rgb(0, 0, 255));
    assert!(near(blue.l, 0.4520) && near(blue.a, -0.0325) && near(blue.b, -0.3115));
}

#[test]
fn every_scheme_colour_round_trips() {
    // Each of background, foreground and the 16 palette colours of every SCHEME_NAMES scheme:
    // from_oklab(to_oklab(c)) differs from c by at most 1 per channel.
}

#[test]
fn out_of_range_input_is_clamped_not_nan() {
    // from_oklab(Oklab { l: 1.5, a: 0.4, b: -0.4 }) and { l: -0.2, .. } give valid Rgb;
    // shift(Rgb(255,255,255), 0.2, 1.0) == Rgb(255,255,255); shift(Rgb(0,0,0), -0.2, 1.0) == Rgb(0,0,0).
}
```

- [ ] **Step 2:** `cargo test -p jetty-ui chrome::oklab` — FAIL (module empty).
- [ ] **Step 3:** Implement with Björn Ottosson's published linear-sRGB↔OKLab matrices, reusing `colors.rs`'s sRGB
  linearisation (`linear`). Use `f32::cbrt` (defined for negatives).
- [ ] **Step 4:** `cargo test -p jetty-ui chrome::oklab` — Passed: 3, Failed: 0.
- [ ] **Step 5:** Commit `feat(jetty-ui): OKLab conversion for the chrome's colours`.

### Task 2: Colour roles

One compile unit: the role engine, the new `ChromeColors` fields, and every use of the removed `bg` field.

**Files:**
- Create: `crates/jetty-ui/src/chrome/roles.rs` (the role table, steps, fold rule, minimum gaps, accent)
- Modify: `crates/jetty-ui/src/chrome/colors.rs` (`ChromeColors`, `chrome_colors` built from roles; the text guards
  stay here)
- Create: `crates/jetty-ui/src/chrome/colors/tests.rs` (move the colour tests out of `chrome.rs`'s test module; the
  font and style tests stay)
- Modify every `.bg` use (find them: `grep -rnE "(colors|chrome)\.bg\b" crates/jetty-ui/src`): `chrome.rs`
  (`apply_style_to` panel_fill, `menu_frame`, `bar_frame`), `overview/frame.rs`, `settings_dialog/controls.rs`,
  `menus/overview_button.rs`, `tabs/drag/shapes.rs`, `tabs/styles.rs`

**Interfaces:**
- Consumes: Task 1's `oklab`.
- Produces, as `ChromeColors` fields (`Color32`), alongside today's fields that keep their names and meaning
  (`hover`, `active`, `popup`, `popup_hover`, `menu`, `menu_hover`, `hint_*`, `pill_on`, `button`, `button_hover`,
  `tab`, `tab_hover`, `tab_active`, `card`, `card_header`, `tab_text`, `strong`, `text`, `dim`, `card_dim`, `dark`):
  - `menu_bar` — raised; the menu bar, egui's `panel_fill` (so the activity panel), the Overview button's badge
    ground. Replaces `bg` there.
  - `well` — recessed, one depth for the tab bar, the settings pane and the Overview sheet. Replaces `bg` in
    `bar_frame`, the Overview sheet, the drag slot's fade and the fill under wrap mode's pinned buttons.
  - `field`, `field_edge` — text fields, drop-downs, the segmented control's trough (replaces `bg` there).
  - `tab_edge`, `tab_hover_edge`, `tab_active_edge` — the tab pills' 1-point borders.
  - `close_hover` — the × button's fill under the pointer.
  - `button_edge` — framed buttons, the workspace switcher, `+ New`.
  - `card_edge`, `preview_edge` — Overview cards and the live preview's border.
  - `scroll_track`, `scroll_thumb` — chrome scroll bars.
  - `accent`, `accent_text` — primary button, switch on, selected segment; `accent_text` is the text on `accent`.
- Removes `bg`. `lift_fills` may go if the fold rule covers mid greys (spec: builder's choice; the tests decide).

- [ ] **Step 1: Write the failing tests** in `chrome/colors/tests.rs`. Each runs over every `SCHEME_NAMES` scheme
  plus the synthetic extremes (Global Constraints); build schemes the way today's
  `chrome_text_is_readable_on_every_grey_background` builds its grey ones.
  - `adjacent_surfaces_keep_their_gap`: OKLab ΔL ≥ `MIN_SURFACE_GAP` for menu_bar/terminal bg, well/terminal bg,
    menu_bar/well, tab/well, tab_hover/tab, tab_active/tab_hover, button/popup, field/well, card/well,
    popup/terminal bg, scroll_thumb/scroll_track.
  - `edges_stand_off_both_sides`: ΔL ≥ `MIN_EDGE_GAP` between each edge and the fill inside it and the surface
    outside it (tab_edge: tab, well; tab_active_edge: tab_active, well; button_edge: button, popup and menu_bar;
    field_edge: field, well and popup; card_edge: card, well; preview_edge: terminal bg, well).
  - `raised_is_lighter_where_there_is_room`: where `lightness(terminal bg) + step` stays ≤ 0.95, `menu_bar` and
    `popup` are lighter than the terminal background and `well` darker.
  - `chrome_text_is_readable_on_every_fill`: extend today's guard lists to the new fills (`strong`, `text` on
    `menu_bar`, `well`, `field`, `tab`, `tab_active`, `button`, `card`; `accent_text` on `accent`) at ≥ 4.5.
  - `roles_hold_on_synthetic_extremes` (Review Focus 1): every field of `ChromeColors` for each extreme is the same
    after a second call (deterministic) and every pair above holds.
  - `the_accent_reads_when_the_blues_are_the_background` (Review Focus 4): a scheme whose `palette[4]` and
    `palette[12]` equal its background still gives `accent` at ≥ `MIN_SURFACE_GAP` from `popup` and `accent_text`
    at ≥ 4.5 on it.
  - `calibration_matches_the_mockups`: on a scheme with background `#1d1f21`, foreground `#c5c8c6` (Tomorrow Night),
    and one with `#ffffff` / `#4d4d4c` (Tomorrow), each role's ΔL from the background is within `0.025` of the
    spec's "Roles and calibration" table (menu bar, tab bar, tab at rest, tab edge, active tab, active tab edge,
    × hover, dialog fill as `popup`, settings pane as `well`, field, field edge, framed button, button edge, scroll
    track, scroll thumb, Overview card, card header).
  - Keep today's ordering tests that still mean something (`the_text_roles_read_in_order_on_every_scheme`,
    `strong_moves_until…`, the guard tests); delete the exact-hex tests (`crisp_dark_chrome_is_a_shade_off_the_terminal`,
    `crisp_dark_tab_and_card_fills`) — the calibration test replaces them.
- [ ] **Step 2:** `cargo test -p jetty-ui chrome` — the new tests FAIL (fields missing: compile error is the
  failure; show it once).
- [ ] **Step 3:** Implement `roles.rs`: a table of roles, each `(parent, signed step, polarity scale, chroma)`;
  `MIN_SURFACE_GAP` and `MIN_EDGE_GAP` constants (start near 0.03 and 0.06; tune to the calibration test, record the
  final values in the ledger). Fold rule: a raised step with no room (resulting L > ~0.97) goes the other way at
  reduced size, and a recessed sibling is pushed so the pair keeps `MIN_SURFACE_GAP`. Edges step toward the text
  side (lighter on dark, darker on light). Accent: `palette[4]`, else `palette[12]`, moved in lightness until
  `accent_text` (white or black, whichever reads better) reaches 4.5 and the gap to `popup` holds; chroma kept.
  `colors.rs` keeps the text guards and runs them on the new fills.
- [ ] **Step 4:** Repoint every former `bg` use as listed in Produces. Run `cargo test -p jetty-ui` —
  report "Passed: N, Failed: 0".
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): the chrome's colours as perceptual roles`.

### Task 3: The `tabs.repo_marker` setting

**Files:**
- Modify: `crates/jetty-config/src/schema/settings/sections.rs` (enum + `TabSettings.repo_marker`)
- Modify: `crates/jetty-config/src/schema/catalogue.rs` (entry after `tabs.position`)
- Modify: `crates/jetty-config/src/schema.rs`, `crates/jetty-config/src/lib.rs` (re-export `RepoMarker`)
- Modify: `docs/user/settings.md` (the `[tabs]` table row and a sentence on what each looks like)

**Interfaces:**
- Produces: `jetty_config::RepoMarker { Dot (default), Underline }`, serde lowercase, `#[non_exhaustive]`, like
  `TabStyle`; `TabSettings::repo_marker: RepoMarker`.
- Catalogue entry: key `tabs.repo_marker`, `Category::TabsAndWindows`, label `"Repo marker"`, hint
  `Some("How a tab shows its git repo")`, `Kind::Choice(&[("dot", "Dot"), ("underline", "Underline")])`,
  `Applies::Now`, `previews: true`.

- [ ] **Step 1:** Failing tests, beside `tabs.style`'s (`schema/edit.rs` tests and the settings tests):
  `repo_marker_defaults_to_dot`, `repo_marker_reads_underline` (`[tabs]\nrepo_marker = "underline"`),
  `an_unknown_repo_marker_is_a_problem` (`"bar"` reported, default kept — as an unknown `tabs.style` is today).
  The catalogue/guide drift tests fail until the docs row exists.
- [ ] **Step 2:** `cargo test -p jetty-config` — FAIL.
- [ ] **Step 3:** Implement; add the guide row.
- [ ] **Step 4:** `cargo test -p jetty-config` — Passed: N, Failed: 0 (drift tests included).
- [ ] **Step 5:** Commit `feat(jetty-config): tabs.repo_marker picks a dot or an underline`.

### Task 4: Tabs — status left, × always, repo marker, per-marker tooltips

**Files:**
- Modify: `crates/jetty-ui/src/tabs.rs` (constants, `TabBarModel.repo_marker`), `tabs/tab.rs` (layout, painting,
  click, tooltips), `tabs/cache.rs` (`tab_width`, cache key), `tabs/drag/shapes.rs` (the floating copy paints the
  same face), `tabs/tests.rs`
- Modify: `crates/jetty-ui/src/app/chrome.rs` (pass `repo_marker` from settings; add a `tab_repo_marker()` accessor
  beside `tab_style()` wherever that lives)

**Interfaces:**
- Consumes: Task 2's `tab_edge`, `tab_hover_edge`, `tab_active_edge`, `close_hover`; Task 3's `RepoMarker`.
- Produces: `TabBarModel { repo_marker: RepoMarker, .. }`; `pub(super) fn tab_width(text_w: f32, marker: RepoMarker) -> f32`;
  `pub(super) fn status_slot(tab: Rect) -> Rect` (left, inside `PAD`), `pub(super) fn close_rect(tab: Rect) -> Rect`
  (right, ~22×22), `pub(super) fn repo_dot_slot(tab: Rect) -> Option<Rect>`-style helper or equivalent; `click_command`
  tests the close rect clipped to the tab's visible part.
- Layout, left to right: status slot (reserved always), title, branch, repo dot (Dot mode, only with a repo), ×.
  Underline mode: a ~3-point bar along the inside of the bottom edge, inset from the corners, in the repo tint.
- The × is drawn on every tab at all times: glyph in `text` at rest, `strong` on `close_hover` under the pointer.
- Tooltips: over the status slot, the status label and message (`describe_tab`'s text for the status); over the repo
  marker, the repo name and path (from the tab's focused terminal's context — add what `TabDeco` needs, e.g. the
  repo path, filled in `context::tab_decos`); elsewhere, today's tab tooltip. The tab's accessibility label adds the
  repo.

- [ ] **Step 1: Write the failing tests** in `tabs/tests.rs` (today's `tab_width` and marker-slot tests there are
  the starting state; `test_frame::HeadlessUi` runs a frame):
  - `tab_width_counts_the_close_button_and_the_dot`: `tab_width(50.0, Dot) - tab_width(50.0, Underline)` equals the
    dot's reserved width; both include the status slot and the close button.
  - `every_tab_paints_a_close_button` — a frame with three tabs, pointer elsewhere: three `×` text shapes.
  - `the_status_slot_is_reserved_without_a_status` — a tab with `Idle` and one with `NeedsYou`, same title: the
    titles start at the same x offset from their tabs' left edges.
  - `a_click_on_the_close_button_closes_and_elsewhere_selects`.
  - `a_covered_close_button_does_not_close` (Review Focus 3): scroll mode, the last visible tab's × half under the
    pinned buttons; a click on the covered half selects nothing and closes nothing.
  - `changing_the_repo_marker_remeasures_tabs` (Review Focus 2): one frame with `Dot`, one with `Underline` on the
    same cache; the second frame's widths are the underline widths.
  - `underline_mode_paints_the_tint_along_the_bottom` and `dot_mode_paints_the_tint_before_the_close_button`.
  - `hovering_a_marker_names_it`: pointer on the status slot → tooltip text contains the status label; on the repo
    dot → contains the repo name.
- [ ] **Step 2:** `cargo test -p jetty-ui tabs` — FAIL.
- [ ] **Step 3:** Implement. Put `repo_marker` into the width cache's key (`font_hash` input). Border each pill with
  its edge role.
- [ ] **Step 4:** `cargo test -p jetty-ui` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): tabs show status left, a close button and a repo marker`.

### Task 5: The Tab markers legend

**Files:**
- Modify: `crates/jetty-config/src/schema/keys.rs` (an unbound `ShowTabMarkers` action, as `TabStyleWrap` is
  unbound), `crates/jetty-ui/src/command.rs`, `command/specs.rs`, `command/kind.rs`, `app/command.rs`,
  `app/keys.rs` (the per-platform table row), `menus/layout.rs` (`HELP` and `TAB`), the tab's context menu
  (`menus/context.rs` `tab_menu`), and their tests. Find every site the way `ShowAbout` is wired:
  `grep -rn ShowAbout crates/`.
- Create: `crates/jetty-ui/src/app/tab_markers.rs` (the dialog body)

**Interfaces:**
- Produces: `Command::ShowTabMarkers`, label `"Tab markers"`; in `HELP` after `OpenUserGuides`, before
  `ShowAbout`. Tab menu: its own group, last.
- The card lists every `StatusView` that `status::marker` draws, each with its marker drawn by `tabs::draw_marker`
  (or the shared marker painter) and its label, then a "Repo" line: the current `tabs.repo_marker` style drawn in a
  sample tint and "Same colour, same git repo". One button, "Close" (neutral), Escape closes.

- [ ] **Step 1:** Failing tests: the `ShowAbout`-style rows in `command/tests.rs` for the new pair;
  `menus/tests.rs` Help entries now include `("Tab markers", .., Some(Command::ShowTabMarkers))`, and the tab menu
  offers it; `the_legend_lists_every_marker` — iterate the `StatusView` variants with an exhaustive `match` (so a
  new variant fails to compile here) and assert each `marker(..)`'s label appears in the dialog's text exactly
  once; `the_legend_shows_the_chosen_repo_marker`.
- [ ] **Step 2:** `cargo test -p jetty-ui` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test --workspace` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): a Tab markers legend in Help and the tab menu`.

### Task 6: Borders and scroll bars

**Files:**
- Modify: `crates/jetty-ui/src/chrome.rs` (`apply_style_to`, `switcher_style_to`, a shared scroll style),
  `workspaces.rs` (switcher), `new_button.rs` (`+ New` and `▾`), `tabs/styles.rs` (the tab bar's two scroll areas
  keep the floating hover bar, set explicitly with a comment naming the rule), `menus/list_scroll.rs` (today
  `ScrollStyle::solid()`: move it to the shared style)
- Test: `crates/jetty-ui/src/chrome.rs` style tests (move to a child file if they outgrow the code)

**Interfaces:**
- Consumes: Task 2's `button_edge`, `field`, `field_edge`, `scroll_track`, `scroll_thumb`.
- Produces: `pub fn scroll_style_to(style: &mut Style, colors: &ChromeColors)` applied by `apply_style_to`.

- [ ] **Step 1: Find egui 0.38's scroll bar knobs.** Read `egui::style::ScrollStyle` and the `Visuals` fields the
  scroll bar paints its track and handle with (in the egui source under `~/.cargo/registry`). Note in the ledger
  which fields set: bar visible at rest, a thin bar widening under the pointer, the track and thumb colours, and the
  space reserved so content stays clear.
- [ ] **Step 2: Failing tests:**
  - `framed_widgets_have_borders`: after `apply_style_to`, `widgets.inactive/hovered/active/open.bg_stroke` are
    1 point in `button_edge` (or the hovered edge); `menu_bar_style_to` keeps frameless menu titles (no stroke).
  - `the_switcher_rests_filled_and_bordered` (replaces today's transparent-at-rest test, if any).
  - `a_list_that_overflows_shows_its_bar_at_rest`: a `HeadlessUi` frame of a `ScrollArea` taller than its
    rect, no scroll input, no pointer: a shape in `scroll_thumb`'s colour is painted.
  - `a_fitting_list_shows_no_bar` (Review Focus 5).
  - `the_tab_bar_keeps_its_height_when_a_tab_overflows` (Review Focus 5): scroll mode, add tabs until they overflow;
    the bar's response height is the same before and after.
- [ ] **Step 3:** `cargo test -p jetty-ui` — FAIL.
- [ ] **Step 4:** Implement.
- [ ] **Step 5:** `cargo test -p jetty-ui` — Passed: N, Failed: 0; `scripts/check.sh`; commit
  `feat(jetty-ui): bordered controls and scroll bars that show at rest`.

### Task 7: Settings well and the accent

**Files:**
- Modify: `crates/jetty-ui/src/app/settings_dialog/draw.rs` (pane well, selected category pill border),
  `settings_dialog/page.rs` (pane), `settings_dialog/controls.rs` (switch on and selected segment in `accent`,
  fields in `field`/`field_edge`), `app/dialog_frame.rs` (`primary_button`), `app/name_dialog.rs`
- Test: `app/settings_dialog/tests.rs`, `app/dialogs/tests.rs`

**Interfaces:**
- Consumes: Task 2's `well`, `field`, `field_edge`, `accent`, `accent_text`, `button_edge`.
- Produces: `pub(super) fn primary_button(ui: &mut Ui, label: &str, chrome: &ChromeColors) -> egui::Response`
  in `dialog_frame` — an accent-filled button with `accent_text`.
- Primary buttons (owner: the accent never goes on a destructive confirm): the settings dialog's **Save**, and the
  name dialog's confirm (**Rename** / **Create**). Neutral: every `Dialog::Confirm` (Quit and End Everything,
  Restart server, Upgrade, End workspace…), Discard, the paste check, consent, reopen's Run. Record any dialog not
  in this list in the ledger with its classification.

- [ ] **Step 1:** Failing tests: `the_settings_pane_sits_in_the_well` (a filled rounded rect in `well` behind the
  pane's rows); `save_is_the_accent_and_cancel_is_not`; `a_switch_that_is_on_is_the_accent`;
  `the_selected_category_has_a_border`; `a_destructive_confirm_is_not_the_accent` (open the Restart server
  confirm; no shape in `accent`); `rename_is_the_accent`.
- [ ] **Step 2:** `cargo test -p jetty-ui settings_dialog dialogs` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p jetty-ui` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): the settings pane is a well and Save takes the accent`.

### Task 8: Activity panel and Overview

**Files:**
- Modify: `crates/jetty-ui/src/app/activity/panel.rs`, `overview/frame.rs`, `overview/rows.rs` / `overview/card.rs`
  (cards and headers with `card_edge`), `overview/preview.rs` (border)
- Test: `app/activity` tests, `overview/overlay_tests.rs` (or the frame tests in `overview/frame.rs`)

**Interfaces:**
- Consumes: Task 2's `menu_bar` (panel), `well`, `card`, `card_header`, `card_edge`, `preview_edge`.
- The activity panel has no row selection: the spec's "selected row" fill is the **expanded** row's fill (today
  `faint_bg_color`), now the panel's `active` role; hover keeps the hover role. Its edge line, header × and header
  line stay.

- [ ] **Step 1:** Failing tests: `the_activity_panel_is_the_raised_shade` (its fill rect in `menu_bar`);
  `an_expanded_row_has_the_active_fill`; `the_overview_sheet_is_the_well` (with and without a scrim);
  `overview_cards_are_raised_and_bordered`; `the_preview_has_an_edge` (a 1-point stroke in `preview_edge` around
  the preview pane when it does not have the keyboard, the accent outline when it does).
- [ ] **Step 2:** `cargo test -p jetty-ui` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p jetty-ui` — Passed: N, Failed: 0.
- [ ] **Step 5:** `scripts/check.sh`; commit `feat(jetty-ui): the activity panel and Overview take the new roles`.

### Task 9: Docs, the owner's look check, and closing

**Files:**
- Modify: `docs/superpowers/specs/2026-12-04-agent-terminal-design.md` §7.10 (borders around controls; tabs are
  bordered pills with status left, × always, repo dot or underline; no lines between areas; one recessed depth)
- Modify: `docs/user/` tab or chrome guide if one describes the tab markers (`grep -rln "status marker\|tint" docs/user`)
- Modify: the module docs that describe the old model (`chrome.rs` "surfaces differ by a shade", `colors.rs`,
  `tabs/tab.rs` "hover close button", `workspaces.rs` "frameless at rest")

- [ ] **Step 1:** Update the docs above; `git grep -n "hover close button\|frameless at rest\|a shade toward its text"`
  returns no stale hit.
- [ ] **Step 2: Screenshots for the owner.** Build, then for each `SCHEME_NAMES` scheme run a sandboxed client
  (temp `XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME` with `[colors] scheme = "<name>"`; never the owner's
  socket) with two tabs (one with a status), the activity panel open, then the Overview, then Settings; take X11
  screenshots (`env -u WAYLAND_DISPLAY DISPLAY=:0`, `--screenshot`). Hand the owner the paths. The owner's verdict
  goes in the ledger; changes it asks for are rulings.
- [ ] **Step 3:** `scripts/check.sh` — report its counts.
- [ ] **Step 4:** Rebase onto `main`, rebuild, re-run the gate (core rules), then retire this plan and the spec
  (`docs/rules/process/specs-and-plans.md` "Retiring"; an ADR for the perceptual-role decision is the natural home for
  the colour model's why), land with `scripts/land.sh`, remove the worktree and branch.

---

## Ledger of rulings

### Pre-flight scan (2026-12-13, against `main` e880563b)

| Rows | Produces / consumes | Found |
|---|---|---|
| Plan claims | egui 0.38.0 in `Cargo.lock`; `SCHEME_NAMES` six schemes; every file named exists; `.bg` users are exactly the six the plan lists (plus `chrome.rs` ×3); `ShowAbout` sites match; `StatusView` (jetty-protocol) is exhaustive, so Task 5's exhaustive `match` works; `tab_style()` lives in `settings_state.rs`, not `app/chrome.rs` | Clean (the plan says "wherever that lives") |
| T1 → T2 | `oklab::{to_oklab, from_oklab, lightness, shift}` | Clean |
| T2 → T4/T6/T7/T8 | the new `ChromeColors` fields | Clean; T2 also touches `drag/shapes.rs`, `controls.rs`, `overview/frame.rs`, which T4/T7/T8 edit later: sequential, no conflict |
| T3 → T4/T5 | `RepoMarker` (`#[non_exhaustive]`, so `jetty-ui` matches need a wildcard, as for `TabStyle`) | Clean |
| T4 → T5 | the marker painter, `RepoMarker` drawing | Clean |
| T2 self | `adjacent_surfaces_keep_their_gap` (≥ `MIN_SURFACE_GAP`, "start near 0.03") vs `calibration_matches_the_mockups` (dark well −0.018 ± 0.025; dark field 0.000 on that well) | **Conflict**, ruled below |
| T4 self | `tab_width(text_w, marker)` has no "has a repo" input, so the dot's width is reserved in Dot mode on every tab | Consistent with "nothing moves"; ruled below |
| T3–T9 self | tests against code they specify | Clean |

### Rulings

- Ruling: `MIN_SURFACE_GAP` may be tuned below the plan's 0.03 start (to about 0.015) where needed to keep the
  owner's medium well depth (dark ΔL ≈ −0.018 from the terminal); the spec's owner ruling on depth beats the plan's
  starting constant — if wrong, the well/terminal pair on dark schemes separates less than other pairs; the test
  still guards a floor.
- Ruling: in Dot mode every tab reserves the dot's width whether or not its terminal has a repo — a tab gaining a
  repo (cd into one) must not change its width ("nothing moves on a state change") — if wrong, tabs without a repo
  are ~10 points wider than needed in Dot mode.
- Ruling (Task 2): the × glyph is text, so `strong` on `close_hover` joins the 4.5 guard (the builder found 3.0–4.4
  on solarized-dark, Tomorrow Night and the mid greys) — the spec's anti-goal is "text below 4.5 on any fill it is
  drawn on" — if wrong, `close_hover` reads slightly weaker than the mockup on those schemes.
- Ruling (Task 2): the Overview card header keeps the mockup's order on both polarities (lighter than the card on
  dark, darker on light), not just a ΔL within tolerance — the order is what makes the header read as a header — if
  wrong, the light header is ~0.02 darker than the builder's first value.
- Ruling (Task 2): near-white light schemes (crisp-light, solarized-light) fold like pure white: menu bar and dialogs
  sit darker than the terminal — the spec's fold rule, as in the approved light mockup — the owner checks it in the
  screenshots; if wrong, those schemes need a per-scheme exception the spec rules out.
- Ruling (Task 2): `oklab::shift` (unused) removed and `oklab::in_gamut` added; the text guard steps by 0.5 % —
  builder's choices inside the role engine — if wrong, cosmetic.
- Ruling (Task 2): pointer states (hover, active, popup/menu/button hover) keep `MIN_SURFACE_GAP` from their rest
  fill on every background, folding away from the text where there is no room toward it — the review found them
  collapsing to ΔL 0 on greys #54–#75 and #008000 — if wrong, a few mid-tone hovers step away from the text.
- Ruling (Task 2): `roles.rs` split into `roles/headroom.rs` and `roles/accent.rs` (pure move) — standards §1.3's
  ~400-line review trigger, with a seam the builder named — if wrong, three files where one would do.
- Final tuning (Task 2): `MIN_SURFACE_GAP` 0.015, `MIN_EDGE_GAP` 0.06, calibration tolerance 0.025; chroma 0.5 for
  surfaces, 0.35 for edges, 1.0 for fields; light-scheme scales 1.0 for surfaces, 1.15 for edges and scroll bars,
  0.55 for the × hover; `lift_fills` kept, as one lightness shift for mid tones then a re-settle; the hint badge and
  pill keep their accent source.
- Ruling (Task 4): the repo marker's tooltip names the repo and its path, the worktree root (else the git directory)
  — what `cd` takes a user to, and what the tab's terminal is in — if wrong, a linked worktree shows its own root,
  not the main clone's.
- Ruling (Task 4): `a_covered_close_button_does_not_close` passed before the change (egui already clips the tab's
  clicks and `+ New` takes the covered half); the clipped close rect's RED is a unit test instead — the frame test
  still guards the behaviour — if wrong, nothing ships differently.
- Task 6, egui 0.38's scroll bar knobs (`style/scroll.rs`, `containers/scroll_area.rs`): visible at rest = `floating:
  true` with every `*_opacity` at 1.0; whether a bar shows is per area (`scroll_bar_visibility`, default only on
  overflow); thin → wide = `floating_width` → `bar_width` (the pointer is sensed over the full `bar_width`); track =
  `Visuals::extreme_bg_color` (also text fields unless `text_edit_bg_color` is set, `Frame::canvas`, keycaps, the
  terminal pane's track); thumb = `widgets.{inactive,hovered,active}.bg_fill` with `foreground_color: false` (also a
  check box's box, radios, sliders); room = `floating_allocated_width`, taken from the content from the frame after
  the bar first shows. Chosen: 6 points at rest, 10 under the pointer, 12 kept beside content.
- Ruling (Task 6): the activity output's anchoring bug (a chunk scrolling into view pushed the text on screen down)
  is fixed in the same commit — it reproduces at e880563b, and the bar's room is what exposed it in an existing test —
  if wrong, one commit carries two changes.
- Ruling (Task 6): the review's Minors on text fields' edge (`field_edge`, the spec's role), the settings pane's
  doubled clearance (spec: reuse its 12 points) and `button_edge` vs `active` go into the fix round with the menu
  check box's contrast — spec deviations and a guard gap, not polish — if wrong, one round costs a little more.
- Ruling (Task 6): the one frame of full-width layout when a list first overflows stays (egui takes the bar's room
  from the previous frame; the solid style would animate instead) — a single frame, not a layout state — if wrong, a
  list re-wraps once as it first overflows.
- Ruling (Task 6): the terminal pane's scrollbar track takes `scroll_track` as a side effect of egui's global track
  colour; its fade and thumb are unchanged — a colour on a bar the spec leaves out of scope — if wrong, the terminal
  track needs its own colour.
- Ruling (Task 7): primary buttons (Save, Rename, Create) show hover as an `accent_text` border, not a fill step —
  no `accent_hover` role in the spec — the owner judges it in the screenshots; if wrong, an `accent_hover` role.
- Ruling (Task 7): the "new terminals" scope pill gets its own `scope_fill`/`scope_text` roles — on the well its text
  read 2.87 on crisp-light — if wrong, one role more than needed. Its fill is the old status amber mixed toward the
  scheme in sRGB, not a perceptual step: the spec's "a role never invents a hue" gets a second exception (a status
  colour the chrome already used), stated where the colour model is retired to — if wrong, on some schemes the pill's
  shape barely separates from the well (its text is guarded).
- Ruling (Task 8): the Overview sheet keeps `MIN_SURFACE_GAP` from every surface its scrim dims (terminal, tab bar,
  menu bar, activity panel) by deriving the scrim's strength per scheme, not by deepening the well — the builder found
  0.009–0.011 against the scrimmed menu bar on jetty-dark and crisp-dark, and the well's depth is the owner's — if
  wrong, the window behind the Overview dims more on some schemes than others.
- Ruling (Task 8): selected Overview rows off a card move off egui's selection blue (text 2.96–4.75) to a guarded
  pair — text below 4.5 on an Overview fill is an anti-goal of this pass — if wrong, the selection colour changes.
- Ruling (final review): the Overview's search box, missing from the plan's file lists, is restyled as a field
  (`field`, `field_edge`), and `hover` keeps its gap from the well — its placeholder read 3.92–4.36 on every bundled
  scheme and off-card hovers vanished on pure white — if wrong, the search box looks like the settings fields rather
  than a hover pill.
- Ruling (final review): `card_edge` keeps `MIN_EDGE_GAP` from `tab_active`, so a selected card header keeps its
  border on dark schemes (it measured 0.015–0.0195) — if wrong, `card_edge` is a little stronger everywhere.
- Task 7 dialog classification (beyond the plan's list): Held (Run / Don't Run / Cancel) and the Close buttons of
  Shortcuts, About and Tab markers are neutral; the palette has no buttons.
