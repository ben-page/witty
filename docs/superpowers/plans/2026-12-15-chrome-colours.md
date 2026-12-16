# Chrome Colours Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags (two, each with a default taken; neither blocks):**
1. **The activity panel keeps one of its two lines (visible).** The line under the header goes. The one on the
   terminal's side **stays**: it is a drag handle that resizes the panel (`app/drags.rs:91-109`, resize cursor at `:152`), and
   product spec §7.10 lists "the activity panel's edge" beside the split separators as a line that carries meaning. To
   remove it too: one line in `panel_ui`, one clause in §7.10. The fills already separate the two areas (ΔL 0.045 or
   more on every bundled scheme).
2. **ADR-0058's rule on hues gets longer.** It says a role never invents a hue, "with two exceptions" (the accent and
   the scope amber). Status words, warnings, errors, links and the highlight are drawn in hues of their own today,
   outside the rule and unguarded. This plan lists and guards them instead of removing them. The alternative is neutral
   text for all of them, which loses the status colours.

The other visible changes are marked **visible** in the decisions table. The largest: on light schemes the Overview's
status words turn dark, because they read at 1.3 to 3.7 today.

**Goal:** Every chrome fill, edge and text colour comes from `ChromeColors` and is guarded: the role engine keeps its
gaps on every background tried (#568) and its order on mid greys (#593), the last egui-default lines, thumb and toggle
become roles (#569), and no chrome text reads under WCAG 4.5 except what the site table below leaves, such as disabled
rows (#570). The colour modules depend one way (#567, #599), and the gaps in the tests close (#572).

**Architecture:**
- `chrome/contrast.rs` is a leaf: the WCAG helpers and text guards. `colors`, `roles` and `oklab` import it.
- The role engine judges a gap on the colour it stores, not on one it repaints later. After the mid-tone shift a surface
  is pushed the shorter way.
- One new edge role, `Divider`. A child module `colors/inks.rs` holds every colour with a hue of its own (status words,
  warning, error, link, highlight, scope), each guarded on the fills it is drawn on.
- `apply_style_to` sets the egui visuals that still carried egui's own colours, so a widget that reads them is guarded.

**Tech Stack:** Rust 1.100, edition 2024, egui 0.38; `insta` (already a dev-dependency of jetty-ui). No new dependency,
no protocol change, no environment variable.

**Spec:** the issues.
- #567: "Move `mix`, `linear`, `contrast` and the text guards … into a leaf module … that both import … No behaviour
  change; the colour tests stay green as they are."
- #599: replace `Roles::shifted`, a `cfg(test)` field, with a test-side helper.
- #568: "settle on the re-painted colour, decide the near-black well …, and run the pair tests over the greys (and
  optionally a coarse RGB grid)."
- #593: the resting tab sits about 0.018 ΔL under the bar shade on 17 greys. "Either keep `tab` above `well` …, or …
  add a test … that caps the inversions at today's 17."
- #569: the activity panel's lines, the terminal scrollbar's thumb and the Overview's Group by toggle are not roles.
- #570: text in unguarded egui colours. "Draw it in a guarded role …, or set the egui visual it reads from
  `chrome_colors` and guard it there, and add the pair to the readability test."
- #572: four test gaps.

**Binding:** ADR-0058 (revised by Task 6); product spec §7.10; `docs/engineering/standards.md` §1.3, §2, §3. The owner's
rulings: chrome colours are a ramp; no chrome fill equals the terminal's colour (a text field is the documented
exception); the active tab is the brightest tab; controls have borders, areas have no lines between them.

## Already done (close or trim at landing)

- **#568, the near-black well.** On #010101 the sheet and the scrimmed window now keep their gap. Since the bar shade
  moved above the terminal on dark schemes, no grey of the 256 misses any pair (probe below). Nothing to decide.
- **#568, its named examples** (#4040e0, #0060a0, #6060ff) pass today. Others fail in their place: 32 of the grid's 729,
  not 8.
- **#570, the Overview row menu's selected row.** `selectable_label` draws its text in egui's `selection.stroke`, not in
  chrome text: 5.32 on dark schemes, 5.03 on light ones. The same holds for the workspace list, the settings drop-downs
  and selected text. The palette, the Show menu and menu mode do fail (the table below).

## What the probe measured

A scratch copy of `chrome/{colors,roles,oklab}.rs` at 9d1090dc, run over 985 backgrounds (256 greys and the 9×9×9 grid
of 0, 32, 64, 96, 128, 160, 192, 224, 255), then over 6,088 (256 greys and an 18×18×18 grid).

| Engine | Backgrounds missing a gap (985 / 6,088) | Tab under the bar shade (985 / 6,088) | Bundled colours changed |
|---|---|---|---|
| Today | 32 / 400, short by at most 0.0012 on the 985 | 29 / 205 (17 of them greys) | – |
| 1. Gaps judged on the stored colour | 1 / not run | 33 / not run | 0 of 6 schemes |
| 2. and `Button` apart from `Well` | 0 / not run | 33 / not run | 0 |
| 3. and the shorter way after the shift | **0 / 0** | **0 / 0** | **0** |

- **#568's cause, confirmed.** `settle` checks `lightness(paint(l))` and returns that lightness. `roles()` then paints
  it *again* (the last loop before `Roles { .. }`), which can round to another byte. Every miss but one is that.
- **The last miss** (`button`/`well` on #602060, 0.0145) is a missing rule: the tests hold that pair, but `Button`'s
  `apart` list names only `Popup` and `MenuBar`.
- **#593's cause.** After `lift_fills` the bar shade lies a hair above the terminal. The second settle pushes it "the
  side it is on": up, past the terminal and then past the menu bar. The tab, now below it, is pushed down. On those
  backgrounds the settings pane also sits above its dialog and the Overview cards below their sheet.
- **Storing the settled colour itself** (dropping the second paint) also gives 0 misses, but moves 16 bundled colours by
  one byte and takes black text on #ff20c0 to 4.499. Step 1 as written below changes neither.
- The active tab folds (#594) on the same backgrounds before and after, compared as sets: 178 of 985, with 34 greys and
  #0000ff among them.

Contrast of today's unguarded text, worst bundled scheme first (WCAG; the floor is 4.5):

| Colour | Where | Lowest | Highest |
|---|---|---|---|
| egui weak text (60% of `text`) | panel, dialog, menu, field, well | 2.30 | 3.94 |
| Status words | well, hover, selection, card fills | 1.26 (light), 2.58 (dark) | 7.91 |
| `warn_fg_color` | well, hover, selection | 1.87 (light), 4.19 (dark) | 6.96 |
| `hyperlink_color` | well (settings pane) | 1.85 (light) | 6.54 |
| Settings errors | well, dialog | 3.86 (gruvbox-dark) | 5.72 |
| `strong` / `text` on egui's selection blue | highlighted rows | 4.30 / 3.11 | 10.13 / 4.75 |

## Every site that draws text in a colour the engine does not guard (#570)

**How it was searched**, at 9d1090dc, over `crates/jetty-ui/src` and `apps`, tests excluded: a grep for every egui
visual and helper that yields a colour (`weak_text_color`, `warn_fg_color`, `error_fg_color`, `hyperlink_color`,
`.weak(`, `ui.weak`, `ui.link`, `hint_text`, `selectable_`, `selection.`, `noninteractive`, `faint_bg`, `.code(`,
`Color32::` constants and constructors); then every text-drawing call (`.text(`, `ui.label`, `RichText`, `Label::new`,
`layout_no_wrap`, `.galley(`, `Button::new`, `colored_label`; 230 hits) and every `status::marker(..).color` read; then
egui 0.38's own source for widgets that call `.weak()` (`Button::shortcut_text`). Hits that name a `ChromeColors` field
were taken as guarded by that field's documented fills. Task 0 repeats the search.

| Reads | Sites | Fix (Task 4) |
|---|---|---|
| Weak text | Hints: `palette/view.rs:169`, `settings_dialog/{draw.rs:230, shortcuts_page.rs:77, editors.rs:98}`. Palette shortcuts: `palette/view.rs:24`. Menu rows' shortcut, `✔` and `›`: `menus/bar.rs:266-270`. The `▾` list's shortcuts: `new_button.rs:323`. Breadcrumb: `menus/mode_view.rs:35`. Search status: `app/search.rs:189`. Output notes: `app/activity/output.rs:329, 344, 356`. About: `app/help.rs:155-159`. Keycap outline: `menus/mode_view.rs:222` | `weak_text_color = Some(dim)` |
| Warning | `overview/rows/paint.rs:318` | `warn_text` |
| Status colour as text | `overview/rows/paint.rs:161` (status word), `:288` (heading) | `status_text` |
| Link | `settings_dialog/{page.rs:191, profiles_page.rs:352}` | `link_text` |
| Error | `error_colour` (`prompt.rs:100`) and its callers in `prompt.rs`, `page.rs`, `profiles_page.rs`, `editors.rs`, `shortcuts_page.rs` | `error_text` |
| Chrome text on the selection blue | `palette/view.rs:99-118`; Show menu `overview/toolbar.rs:190, 209`; menu mode's highlighted row: shortcut and faint badge (`menus/bar.rs:258-271, 371-384`); the input method's active range (`field_text.rs`, called by `toolbar.rs:141` and `app/search.rs:162`) | `highlight_text` |
| **Left as they are** | `app/banner.rs` (white on its own reds, 6.59 or more); the upgrade veil (5.44 or more, over white); the Overview button's count (picks its ink by contrast); disabled rows and `PillLook::NoMatch` (faded because inactive); marks and dots (shapes, not text); selected text in a field that has an error | – |

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #568: where the colour is judged | Before the last repaint | Judge the colour stored. Keep the target lightness for later steps, so no bundled colour moves. | Storing the settled colour: simpler by one array, but 16 bundled colours move a byte and one synthetic text pair fails. |
| #593: fix or cap | 17 greys inverted, untested | Fix: after the shift a surface goes the shorter way. Also puts the dialog, pane and card back in order. **Cost:** on 33 more of the 985 backgrounds (17 greys) the bar shade lies under the terminal instead of above the menu bar, as it already does on 33 neighbouring greys. No bundled scheme. | Capping at 17 keeps three inversions. Always pushing away from the text: breaks `the_bar_shade_follows_the_polarity`. |
| #569: the two lines (**visible**) | Both egui grey | The edge stays, as `divider`; the header's line goes, its space stays. See flag 1. | Keeping the header line: a line between areas with no meaning. |
| #569: one knob, not one line (**visible**) | Split separators, menu separators and the scratch terminal's edge read the same egui grey | All read `divider` (`noninteractive.bg_stroke`). crisp-dark changes by one byte (#3c3c3c to #3c3c3d). solarized-dark and gruvbox-dark separators get stronger (ΔL 0.08 to 0.13 off the terminal). | Fixing the panel alone leaves the same unguarded grey beside it. |
| #569: terminal scrollbar (**visible**) | Thumb is 60% text, track the chrome's | `scroll_thumb` over `scroll_track`, one look for every scroll bar. The thumb is a little quieter: ΔL 0.33 to 0.24 on dark, 0.29 to 0.28 on light. | A role of its own at 0.32: keeps the look, and two scroll bars differ side by side. |
| #569: Group by (**visible**) | Selection blue, no trough | The settings dialog's segmented control, moved to `chrome/segmented.rs` and shared. Wider by about 2 points, worked out from its margins; Task 3 measures it. | A second copy of the control in the toolbar. |
| #570: weak text (**visible**) | 2.3 to 3.9 | `dim`, for all of it through one visual. Shortcuts, hints and notes read stronger. | Colouring each site: the next `ui.weak` is unguarded again. |
| #570: status words (**visible**) | The marker's colour | The marker's hue, moved until it reads on every row fill. On light schemes the words turn dark (amber #e5a50a to #715205 on crisp-light). On dark ones Failed, Working and New output lighten. The dots keep their colours. | Plain `text`: guarded and simpler, but a status heading loses its colour. |
| #570: highlighted rows | `strong` on the blue | egui's own pair becomes `highlight` and `highlight_text`, unchanged on every bundled scheme. A fill too close to its surface moves in lightness (at most 0.03 on the grid). | The accent fill: a loud row, and ADR-0058 keeps the accent for primary and on states. |
| ADR-0058's hue rule | Two exceptions named, more drawn | Every fixed hue is listed in `colors/inks.rs` and guarded. See flag 2. | Neutral text: status headings, warnings and errors lose their colour. |
| Pinning the bundled colours | A few hex pins | One `insta` snapshot of `ChromeColors` for the six schemes, taken before any change. | "Byte-identical" stays a claim. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh chrome-colours`, then `cd ~/Solutions/jetty-chrome-colours` or
  use absolute paths. Never the EnterWorktree tool (it stops for a permission prompt). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate can
  take an hour here: between a task's commits, jetty-ui's tests, clippy, fmt and doc are enough. The full gate runs at
  each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits, scope `jetty-ui` (docs: `docs(adr)`, `docs(plans)`), staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleeps as synchronisation in tests. Colours are computed once per scheme change
  (`chrome_colors`), never in a painter: no contrast search per row or per frame.
- A painter reads a `ChromeColors` field or a visual `apply_style_to` sets. It never mixes colours.
- **The snapshot is the proof.** Tasks 1 and 2 leave it unchanged. Tasks 3 and 4 only add lines to it. Any other diff is
  a stop: find out why.
- A test file over about 400 lines is split before this plan adds to it (Tasks 1 and 5 name the splits).
- **In flight beside this:** one server-lane session. crash-notice edits `overview/rows/paint.rs` (`RowPaint::plain`
  only; it leaves the `Row::Notice` arm to this plan), `overview/tests.rs` and `app/overview_look_tests.rs`. Keep edits
  there additive and rebase before landing. Next in this lane: overview-polish edits the Overview's toolbar (#182), and
  frame-allocs the tab bar and menu bar.
- Leave #594 (the active tab's fold) alone. Do not raise `MOST_FOLDS`; it stays 35.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it at the end as "## Ledger of rulings".

## Review Focus

1. **A light scheme's Overview.** Status words, a notice and the Show menu must all read, at rest, hovered and selected.
   Pinned by `every_ink_reads_on_its_fills`.
2. **A menu opened from the keyboard.** Its highlighted row holds a label, a shortcut, a check mark and a badge, each
   drawn by different code. Pinned by `a_highlighted_menu_row_reads`.
3. **The scheme changes while windows are open.** Every colour must follow, egui's visuals included; none may be cached
   outside `ChromeColors`. Pinned by `restyling_replaces_every_visual`.
4. **An input method composing in the search box.** The active range is drawn on the highlight. Pinned by
   `an_active_preedit_reads`.
5. **A background near the dark/light crossover** (about #757575), where the roles fold, shift and settle twice. Pinned
   by the grid tests of Task 2.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-ui/src/chrome* crates/jetty-ui/src/overview
      crates/jetty-ui/src/menus crates/jetty-ui/src/palette crates/jetty-ui/src/app docs/adr/0058*`. Adjust tasks with
      a ruling for each relevant change.
- [ ] Repeat the #570 search (the grep terms above) and diff its hits against the site table. Add new ones.
- [ ] Re-locate: `grep -n 'fn settle\|fn place\|lift_fills\|shifted' crates/jetty-ui/src/chrome/roles*.rs
      crates/jetty-ui/src/chrome/roles/*.rs`, `grep -rn 'noninteractive.bg_stroke\|ui.separator' crates/jetty-ui/src`,
      `grep -rn 'fn segmented\|field_text::job\|error_colour' crates/jetty-ui/src`.

## Task 1: The colour modules depend one way (#567, #599; no behaviour change)

**Files:**
- Create: `chrome/contrast.rs`, `chrome/roles/{table,settle}.rs`, `chrome/colors/inks.rs`,
  `chrome/colors/tests/{surfaces,tab_ramp,text,calibration,pinned}.rs` and the snapshot `insta` writes.
- Modify: `chrome.rs`, `chrome/{colors,roles,oklab}.rs`, `chrome/roles/{accent,headroom}.rs`, `chrome/colors/tests.rs`.

(All under `crates/jetty-ui/src/`, as in every task below.)

**Interfaces (produces):**
- `chrome::contrast`: `mix`, `linear`, `contrast`, `ensure_contrast`, `outread`, `dim_text`, `MIN_CONTRAST`, `color32`,
  `contrast32`, as narrowly visible as their users allow. It imports nothing from `chrome`.
- `colors/inks.rs`: `scope_colors` and `hint_fills`, moved. Task 4 adds to it.
- `roles/table.rs`: `Role`, `Move`, `Spec`, `TABLE`. `roles/settle.rs`: `settle`, `place`, `elevate`, `way`,
  `keeps_its_gaps`. `roles.rs` keeps `Roles`, `roles()` and the gap constants.
- `#[cfg(test)] pub(crate) fn shifts(bg: Rgb) -> bool` in `roles.rs`: whether `lift_fills` moves `bg`'s roles. `roles()`
  and `shifts()` share one private function that returns both answers; `Roles` has the same fields in every build.
- `colors/tests.rs` keeps the fixtures: `EXTREMES`, `on`, `all_schemes`, the pair lists, `text_matrix`, the asserts, and
  a new `greys()` that replaces the three copies of the 256-grey iterator.

- [ ] **Step 1: The snapshot first.** `the_bundled_schemes_colours_are_pinned` (`tests/pinned.rs`): one text snapshot,
      one line per scheme and field, `crisp-dark menu_bar #2c2c2e`, built from `ChromeColors`' `Debug` output so a new
      field appears by itself. Colours with alpha show it. Break: raise `MenuBar`'s step by 0.01. Commit
      `test(jetty-ui): the bundled schemes' chrome colours are pinned`.
- [ ] **Step 2: Split the tests** (899 lines) into the files above, names and assertions unchanged. Equal counts before
      and after: `cargo test -p jetty-ui --lib chrome::`.
- [ ] **Step 3: Move the helpers**, then split `roles.rs` (716 lines). Pure moves. Check the direction:
      `grep -rn 'colors::' crates/jetty-ui/src/chrome/{roles.rs,roles,oklab.rs,contrast.rs}` prints nothing.
- [ ] **Step 4: Drop `shifted`** for `shifts`. `active_tab_folds` and `the_active_tab_is_the_brightest_tab` call it.
      `grep -rn 'cfg(test)' crates/jetty-ui/src/chrome/roles*` shows no field. Break: `shifts` returns `false` (both
      tests report misses).
- [ ] Gate; the snapshot is unchanged. Commits `refactor(jetty-ui): the contrast helpers are a leaf module`
      (`Refs #567`), `refactor(jetty-ui): Roles has one shape in every build` (`Refs #599`).

## Task 2: The role engine keeps its gaps and its order everywhere (#568, #593)

**Files:** Modify `chrome/roles.rs`, `chrome/roles/{table,settle}.rs`, `chrome/colors.rs` (docs of `tab`),
`chrome/colors/tests.rs`, `tests/{surfaces,tab_ramp}.rs`.

**The three rules, exactly:**
1. **Judge what is stored.** For a target `l`, `settle` computes `t = lightness(paint(l))`, then
   `shown = lightness(paint(t))`. The gaps are checked on `shown`, against the other roles' `shown` values and the
   parent's. It returns both. Steps, `place`, `cut` and `lift_fills` keep reading the `t` values, and `roles()` still
   stores `paint(t)`. So the colour judged is the colour stored, and no bundled colour moves. `shown` of `Bg` is its own
   lightness.
2. **`Button` keeps apart from `Well`** too (a framed button sits on the bar shade; the tests already hold the pair).
3. **The shorter way.** In the pass after `lift_fills`, a `Surface` or `Stack` role is settled from its lifted place
   both ways, and the result nearer that place is kept; a tie goes away from the text. A `Toward` role keeps the way it
   was placed, as today.

- [ ] **Step 1: Failing tests.** Add `grid()` to the fixtures: the 729 colours of the probe's 9×9×9 grid. Build the
      colours of `all_schemes()`, `greys()` and `grid()` once (a `LazyLock`), and share them.
  - `adjacent_surfaces_keep_their_gap`, `edges_stand_off_both_sides`,
    `pointer_states_keep_their_gap_from_the_rest_fill` and `chrome_text_is_readable_on_every_fill` run over all of them.
    Each collects its misses and prints them all. Expect red: the probe's 32 backgrounds between them, none for text.
  - `mid_tones_keep_their_order`: over all of them, `tab > well`, `tab_hover > tab`, `card > well`, `popup >= well`
    where the terminal's lightness is over 0.05, in stored lightness. Expect red: the same
    29 backgrounds for `well` against the tab, the card and the dialog, #414141 first.
  - `picker/tab_active` joins `surface_pairs`.
- [ ] **Step 2: Implement rule 1.** The gap misses go to one background, #602060. The order misses rise from 29 to 33,
      which is expected. Then rule 2: no gap misses, 33 order misses. Then rule 3: none of either. Record each count.
      Different counts mean the code differs from the probe's: find out why before going on.
- [ ] **Step 3: Breaks.** Judge `t` instead of `shown`; drop `Well` from `Button`; keep the side the shift left a
      surface on. Each reddens its own test.
- [ ] **Step 4:** `the_active_tab_is_the_brightest_tab` and `the_picker_is_the_strongest_fill_on_the_bar` pass
      untouched, with `MOST_FOLDS` at 35. `the_bar_shade_follows_the_polarity` passes untouched. The snapshot is
      unchanged.
- [ ] **Step 5: Docs.** `tab`'s field doc loses its list of greys. `settle`'s doc says what it judges and why (whole
      bytes are coarse near black, and a repaint can round again).
- [ ] Gate. Commits `fix(jetty-ui): a chrome role keeps its gap in the colour it is stored as` (`Refs #568`),
      `fix(jetty-ui): the bar shade stays under the tabs on mid greys` (`Refs #593`).

## Task 3: The last three pieces become roles (#569)

**Files:**
- Create: `chrome/segmented.rs`, `chrome/segmented/tests.rs`.
- Modify: `chrome.rs`, `chrome/roles/table.rs`, `chrome/colors.rs`, `chrome/colors/tests.rs`, `chrome/tests.rs`,
  `app/activity/panel.rs`, `app/activity_tests.rs`, `app/panes.rs`, `app/scratch.rs`, `app/scrollbar.rs`,
  `app/settings_dialog/controls.rs`, `app/settings_dialog/controls/tests.rs`, `overview/toolbar.rs`,
  `app/overview_look_tests.rs`.

**Interfaces (produces):**
- `Role::Divider`, after `PreviewEdge`: `edge(0.13)`, apart from `Bg`, `MenuBar`, `Menu` and `Popup`. The probe found
  no miss on 985 backgrounds. `ChromeColors::divider`. `apply_style_to` sets
  `widgets.noninteractive.bg_stroke = Stroke::new(EDGE_W, divider)`.
- `chrome::segmented::segmented(ui, names: &[&'static str], now: Option<usize>, disabled: Option<(usize, &str)>,
  colors: &ChromeColors) -> Segmented`, with `Segmented { picked: Option<usize>, current: Option<Rect> }`. `current` is
  the selected segment's rect, for the Overview's keyboard outline. The look, `focus_edge` and `left_to_right` move with
  it. The settings dialog's `segmented` keeps its signature and maps values to indexes.

- [ ] **Step 1: `Divider`.** Failing tests:
  - `edge_pairs` gains `divider` with the terminal, `menu_bar`, `menu` and `popup`.
  - `app/activity_tests.rs`, from `timed_panel()`: `the_panels_edge_is_the_divider` (one vertical line on the terminal's
    side, `chrome.divider`, for both sides of `PanelSide`), and `the_panels_header_has_no_line` (no horizontal line
    segment inside the panel; the first row's top is where it was, within a point: measure it before the change).
  - A split (`split(..)` in `app/test_support.rs`) draws its separator in `divider`.
  - Then implement. The painters name the role (`self.chrome.divider`, `f.colors.divider`), not the visual. Break: leave
    `bg_stroke` unset and a menu's separator is egui's grey (assert it on a drawn menu, `menus/tests.rs` fixtures).
- [ ] **Step 2: The terminal's scrollbar.** `draw_bars` takes `scroll_thumb` and `scroll_track` from `self.chrome`.
  - Pairs, in `surface_pairs`' style, at `MIN_EDGE_GAP`: the thumb off the terminal (0.073 at worst on the fine grid),
    and the thumb off the track as it is drawn, at `TRACK_ALPHA` over the terminal (0.12 at worst).
  - A drawn test beside `hovering_the_right_padding_shows_the_bar`: with the lane hovered, the track rect and the thumb
    rect have those colours. Use a styled context and `thumb_of` (`app/pointer_tests.rs`). Break: the old colours.
- [ ] **Step 3: Group by.** Move the control first, with its tests that need no settings type, as a pure move. Then the
      toolbar uses it, `focus_outline` around `current`.
  - `group_by_is_a_segmented_control` (`app/overview_look_tests.rs`, `styled(with_overview())`): one `field` trough with
    a `field_edge` border in the toolbar; the selected name sits on `accent` in `accent_text`; the other has no fill.
  - A click on `Workspace` still switches the grouping, the keyboard path (`ToolbarItem::GroupBy`) still works, and
    `with_overview` at 800 points wide overflows by no more than 4 points over today (#182 is overview-polish's).
  - After a click the segment must not keep egui's keyboard focus: the Overview owns the keys. Assert
    `ctx.memory(|m| m.focused())` is what it was before. Break: `accent` replaced by the visual's fill.
- [ ] Gate. The snapshot gains six `divider` lines and nothing else. Commits
      `fix(jetty-ui): separators and the activity panel's edge are a colour role`,
      `fix(jetty-ui): the terminal's scrollbar takes the chrome's scroll colours`,
      `fix(jetty-ui): Group by is the segmented control` (`Refs #569`).

## Task 4: No chrome text under 4.5 (#570)

**Files:** Modify `chrome.rs`, `chrome/colors.rs`, `chrome/colors/inks.rs`, `chrome/colors/tests.rs`, `tests/text.rs`,
`chrome/tests.rs`, `status.rs`, `field_text.rs`, `overview/{rows/paint,toolbar}.rs`, `palette/{view,view_tests}.rs`,
`menus/{bar,mode_view}.rs`, `menus/tests.rs`, `app/search.rs`, `app/overview_look_tests.rs`,
`app/settings_dialog/{prompt,page,profiles_page,editors,shortcuts_page}.rs`.

**Interfaces (produces), all `ChromeColors` fields:**

| Field | Starts from | Guarded at 4.5 on |
|---|---|---|
| `status_text: StatusInks` | `status::colours` | `well`, `hover`, `selection`, `card`, `card_header`, `card_hover` |
| `warn_text` | egui's `warn_fg_color` for the polarity | `well`, `hover`, `selection`, `popup` |
| `error_text` | `ERROR_ON_DARK` / `ERROR_ON_LIGHT` (moved to `inks.rs`) | `well`, `popup`, `field` |
| `link_text` | egui's `hyperlink_color` for the polarity | `well`, `popup` |
| `highlight`, `highlight_text` | egui's `selection.bg_fill`, `selection.stroke.color` | the text on the fill; the fill a surface gap from `popup`, `menu`, `field`, `menu_bar` |

- `StatusInks` (in `status.rs`, beside `marker`): one colour per status that has a marker;
  `of(StatusView) -> Option<Color32>`. A test holds `of(s).is_some() == marker(s).is_some()` for every status.
- The guard is `ensure_contrast`. `highlight` moves in lightness, hue kept, in steps of 0.005 to the nearest lightness
  that keeps the gaps (away from the text first), then its text is guarded on it. Unmoved where it already does.
- `apply_style_to` also sets `weak_text_color = Some(dim)`, `warn_fg_color`, `error_fg_color`, `hyperlink_color`,
  `selection.bg_fill` and `selection.stroke.color`.
- `field_text::job`'s `active_bg` becomes the active range's background **and** text colour.
- `entry_button` takes whether the row is highlighted. Its shortcut, `✔` and `›` are then `highlight_text`, else weak. A
  faint badge's letter: `dim` at rest, `highlight_text` on a highlighted row, else `text`.

- [ ] **Step 1: Failing tests on the colours** (`tests/text.rs`), over the schemes, greys and grid:
  - `every_ink_reads_on_its_fills`: the table above, as new `text_matrix` rows. Add `dim` on `menu_hover` (a hovered
    menu row's shortcut; 4.72 at worst today, so it needs no change) and `highlight_text` on `active` (the number box's
    selected text, `numbers.rs:91`; if it misses, set that scope's stroke to `strong`).
  - `the_highlight_stands_off_its_surfaces`, with today's pair unchanged on the six bundled schemes.
  - Break: skip the guard for one status; drop `field` from the highlight's surfaces.
- [ ] **Step 2: Failing tests on the wiring** (`chrome/tests.rs`):
  - `egui_reads_no_colour_of_its_own_for_text`: after `apply_style_to`, each visual above equals its field, for every
    bundled scheme.
  - `restyling_replaces_every_visual`: a style built for crisp-dark, then crisp-light, equals one built for crisp-light
    alone.
- [ ] **Step 3: Failing tests on what is drawn**, each on crisp-dark and solarized-light (the worst of each kind). Read
      the text's colour and the fill under it from the shapes, and compare with `contrast32`:
  - `a_highlighted_palette_row_reads`: label and shortcut (`palette/view_tests.rs`; `:114` expects `strong` today).
  - `a_highlighted_menu_row_reads`: label, shortcut, check mark and faint badge, in menu mode (`menus/tests.rs`, over
    its menu-mode fixtures; split a child file off, it is 2,800 lines).
  - `the_show_menus_chosen_filter_reads`, `a_status_heading_and_word_read` (at rest, hovered, selected with and without
    the keys) and `a_notice_row_reads`, in `app/overview_look_tests.rs` with `text_colors` and `fills_under`.
  - `an_active_preedit_reads` (the Overview's box and the search bar; fixtures in `app/ime_field_tests.rs`).
- [ ] **Step 4: Implement**, site by site from the table above. `error_colour(dark)` goes; its callers read
      `error_text`. `paint.rs` reads `status_text`; the markers keep `Marker::color`. `shortcut_color` in
      `palette/view.rs` returns `highlight_text` or weak.
- [ ] **Step 5:** Repeat the site search. Every hit is in the table's "Left as they are" row or reads a guarded colour.
      Put the result in the ledger.
- [ ] Gate. The snapshot gains lines only. Commits, one per family:
      `fix(jetty-ui): weak text is the guarded dim`, `fix(jetty-ui): status words, warnings and errors read on every
      scheme`, `fix(jetty-ui): highlighted rows read on every scheme` (`Refs #570`).

## Task 5: The test gaps (#572)

**Files:** `app/help.rs` (its test), `app/activity/output/tests/layout.rs`, `app/activity_tests.rs`,
`app/overview_look_tests.rs`, `tabs/tests.rs`, new `tabs/tests/tooltips.rs`. If a file is past 400 lines by now, split
it first.

- [ ] `shortcuts_draw_each_key_in_a_box` (`app/help.rs`) applies the chrome's style (`apply_style`) and expects
      `chrome.field`. Break: `keycap_format` reads `extreme_bg_color`.
- [ ] `an_outputs_box_is_a_field` (`app/activity_tests.rs`, from `timed_panel()` with row 1 expanded and its output
      given): the box's fill is `chrome.field`. `label_output` (`layout.rs:69`) takes `colors().field` instead of the
      visual. Break: `output_ui` fills with `extreme_bg_color`.
- [ ] Move the two tooltip tests and `tooltip_galley` from `tabs/tests.rs` (3,048 lines) to `tabs/tests/tooltips.rs`.
      Add `away_from_its_markers_a_tabs_tooltip_is_the_tabs_own`, with `marked_bar` and `hover_at`:
  - a cut title with a status: the title and the status line, no repo name or path;
  - a short title with a status: the status line only;
  - a short title without a status: no tooltip.
  - Break: the `_ if cut || marker.is_some()` arm of `describe_tab` shows nothing.
- [ ] `a_selected_row_off_a_card_reads_without_the_keys` (`app/overview_look_tests.rs`, as
      `a_selected_row_off_a_card_reads`, then `move_keyboard(&mut app, KeyboardAt::Preview)`): the fill is
      `selection` at half strength over `well`, composited as egui does, and every text on the row reads on it. Break: draw its
      de-emphasised text in `dim` at a fill `dim` is not guarded on (assert the colour is not `dim`).
- [ ] `no_line_is_drawn_between_a_cards_rows` (same file, `styled(with_two_cards())`, over `out.shapes` with their clip
      rects): each `card_edge` outline of a header or body row runs past the row, and its clip rect ends at the row, so
      neither open end is inside the clip. Break: `paint_row` uses `ui.painter()`.
- [ ] Gate. Commit `test(jetty-ui): the keycap fill, the tab tooltip and two Overview looks are pinned` (`Refs #572`).

## Task 6: Screenshots and the docs

- [ ] **Screenshots for the owner**, before (a build of the branch's merge base) and after. `docs/rules/process/` has no
      file on GUI checks; this is the method. Never the owner's live socket, never keys on `:0`.
  - `SB=$(mktemp -d /tmp/jcc.XXXXXX)`, then `$SB/run` (mode 0700), `$SB/state`, `$SB/config/jetty/config.toml` holding
    `[colors]` and `scheme = "…"`.
  - Start `Xvfb :97`. Run the branch's own `target/debug/jetty` with `env -u WAYLAND_DISPLAY DISPLAY=:97
    WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json XDG_RUNTIME_DIR=$SB/run
    XDG_STATE_HOME=$SB/state XDG_CONFIG_HOME=$SB/config`.
  - `--debug-action NAME` opens a state; `--screenshot FILE MS` saves it. For a state that needs keys, use python-xlib's
    XTEST on `:97` and focus the window first. Stop with `scripts/gui-check-raise.sh --stop $SB`.
  - Keep the files outside the repo and give the owner their absolute paths.

  | Shot | Schemes | Shows |
  |---|---|---|
  | 1. Split panes with the activity panel open (`split_right`, `toggle_activity_panel`) | crisp-dark, solarized-dark, crisp-light | the edge kept, the header line gone, separators |
  | 2. A terminal scrolled back, pointer on the lane | crisp-dark, crisp-light | the thumb and track |
  | 3. The Overview by status (`open_overview`), then by workspace, a row hovered | crisp-dark, crisp-light, solarized-light | Group by, status words |
  | 4. The palette with a row highlighted (`command_palette`) | crisp-dark, solarized-light | shortcuts, the highlight |
  | 5. A menu opened from the keyboard, a row with a shortcut highlighted | crisp-dark, solarized-light | shortcut, badge, separators |
  | 6. Settings with a search hint and a field error (`open_settings`) | gruvbox-dark, crisp-light | hint, error, link |

- [ ] **ADR-0058**, revised per `docs/rules/process/docs-and-rules.md` (status line, body as it now stands, one
      `## Revisions` entry quoting each replaced sentence):
  - Minimum gaps: judged on the colour stored; after the mid-tone shift a surface goes the shorter way.
  - Hues: the closed list grows from two to every ink in `colors/inks.rs`: the accent, the scope amber, the hint tints,
    the status words, warning, error, link and highlight. Each is a fixed hue moved in lightness until it reads.
  - `divider`, what reads it, and that the activity panel's edge is kept because it is a drag handle.
  - Consequences: remove the #567, #568, #569 and #570 bullets and clauses; the terminal scrollbar uses the chrome's
    scroll pair; the tests cover 256 greys and the RGB grid, and a snapshot pins the bundled schemes.
- [ ] Product spec §7.10 needs no change: check its list of kept lines still matches the code. Fix the module docs of
      `chrome.rs`, `colors.rs` and `roles.rs`, and `grep -rn '#567\|#568\|#569\|#570\|#593' crates docs/adr`.
- [ ] Commit `docs(adr): ADR-0058 covers every chrome ink and judges gaps on the stored colour`
      (`Refs #568 #569 #570 #593`).

## Task 7: Close the plan

- [ ] **Follow-ups.** Before landing, do those the work turned up that are closely related (these issues, the files
      changed here, what the reviews found in them), need no owner decision and take half a day or less. Defer only what
      needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or what
      is larger. File each deferred item as an issue and recommend it. One is known and needs a ruling: **status dots
      and the activity panel's marks on light schemes** are 1.3 to 3.7 against their fills, where WCAG asks 3 for a shape.
      Recommend the status words' colours for them too. It changes each status's colour on every tab, so ask.
- [ ] **Rebase** onto `main`. `git log --oneline <old-base>..main -- crates/jetty-ui docs/adr/0058*`: re-read anything
      that touched these files, above all crash-notice's Overview row. Rebuild.
- [ ] **Gate:** `scripts/check.sh`, with counts.
- [ ] Write "## Ledger of rulings" into this file and commit it (`docs(plans): the chrome-colours plan's ledger`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for:
  - 567: the contrast helpers are a leaf module.
  - 599: `Roles` has no test-only field.
  - 568: gaps are judged on the stored colour; no miss on 985 backgrounds; the near-black case was already gone.
  - 593: fixed, not capped; say that the bar shade lies under the terminal on those greys.
  - 569: name the kept edge and the removed header line.
  - 570: name the sites left as they are, and why.
  - 572: the four pins.
  - Comment on #594: its folds are unchanged (35), and where the engine now lives.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: check each decision has its home (ADR-0058, the
      module docs), `git grep -n 2026-12-15-chrome-colours`, delete the file, name the sha of its last version in the
      commit, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/chrome-colours` branch. Report the ledger, the counts, the issues
      filed, and the screenshots' paths.

## Ledger of rulings

Executed 2026-12-15 on base 3f428d8e. Full gate at the base: Passed: 7115, Failed: 0. At the last code commit: see the
landing. The engine's counts came out as the probe said at each step (gap and order misses of 985: 32 and 29, then 1 and
33, then 0 and 33, then 0 and 0). A scan of all 16,777,216 backgrounds found no missed gap, and the order broken on pure
black alone (dialogs under the shade).

| Ruling | Why | Cost if wrong |
|---|---|---|
| `Button` stays apart from `Well`, though the shorter way alone also gives no miss; a direct `settle` test holds it. | The table states the intent: a framed button sits on the bar shade. | One redundant table entry. |
| **Visible:** a pressed menu row takes the hovered fill (`menu_hover`), not `active`. | Its shortcut is `dim`, which read 3.51 to 3.65 on `active` on dark schemes; the goal is no chrome text under 4.5. A menu's check box already did this. | No darker flash during a click; one line back, and the gap with it. |
| **Visible:** in the settings drop-downs a keyboard-focused row takes `menu_hover` too. | egui draws it with the pressed fill. | A quieter focused row; scope the fill to rows with a shortcut. |
| `highlight` is not held off the bar shade (`well`), where it fills selected text and the recording chord button. | egui's pair stays unchanged on the bundled schemes; crisp-light's is ΔL 0.0143 off it, the floor is 0.015. | A selection 0.0007 under the surface gap; its text reads. |
| The slider's number box draws selected text in `strong`. | `highlight_text` misses on `active`, the stated fallback. | None known. |
| An armed link in the terminal is guarded on the terminal's background too. | Found by the final review: egui's raw colour, 1.81 at worst on the test backgrounds. No bundled scheme's changes. | A lighter or darker blue on an odd custom background. |
| Product spec §7.10's kept lines gained the scratch terminal's bottom edge. | It is a resize handle drawn before this work; the list had missed it. | One clause. |
| The settings shot shows the settings file's error, not a field's. | The same colour on the same dialog, reachable without a fixture. | None. |
| The docs task had no review of its own; the whole-branch review checked its claims. | Docs, one pure test move and one tighter assertion. | A finding one review later. |
| Status dots, panel marks and the preview's outline go to one issue for the owner. | Shapes under 3:1 on light schemes; changing them recolours every tab. | – |

Measured: the panel's first row is 40.0 points under the panel's top before and after. Group by is 4.0 points wider (156.3
to 160.3 in Inter) and 6 taller (26 to 32); the toolbar at 800 points overflows by 31.7 where it was 27.7.
