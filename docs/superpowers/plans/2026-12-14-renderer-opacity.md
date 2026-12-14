# Renderer Opacity and Grid Limit Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- An explicit cell background stays opaque below `[window] opacity` 1.0 even when its colour equals the scheme's (#84).
- A window on a display that does not composite draws at opacity 1.0 instead of a dark default background (#86).
- A pane asks the server for no more rows than the renderer can draw (#403).
- `atlas.rs` is split by responsibility, and real control bytes in a command line are tested in real shells (#90).

**Unsettled, for the owner (#86):** the issue asks to read the surface's alpha mode. eframe 0.38 gives an app no way to
read it. egui-wgpu keeps the mode private (`egui-wgpu-0.38.0/src/winit.rs:15`, chosen at `:210`), and eframe's
`Frame` has no accessor (`eframe-0.38.0/src/epi.rs`). This plan uses the display's compositing instead (decision 2).
A surface with no transparent alpha mode on a *compositing* display (NVIDIA's X11 Vulkan driver is the usual report;
NOT MEASURED here) still draws dark. Closing that gap needs an upstream accessor (an egui PR), which the owner previews
before anything is posted. The closing comment on #86 says so.

**Architecture:**
- **#84.** `Palette::resolve` returns `(Rgb, CellBg)`. `CellBg::Default(rgb)` comes only from `Color::Default` in the
  background slot without `INVERSE`; everything else is `CellBg::Explicit(rgb)`. `build_cells` leaves a cell's
  background slot empty only for a `Default` background that no tint changed. Every other cell gets an opaque fill.
- **#403.** A public `jetty_render::GridLimit` (one buffer's instance slots) owns the "rows that fit" rule. Two places
  use it: `FrameMemory::rows_that_fit` (the backstop, still logged at `error`) and the window's `pane_widgets`, which
  clamps the `Resize` it sends. The renderer and the UI therefore cannot disagree.
- **#86.** `jetty_platform::compositing(window)` reports `Composited` (any Wayland display), `NotComposited` (X11 with
  no owner of `_NET_WM_CM_S<screen>`) or `Unknown` (anything else, or a failed check). `ClientApp::new` asks it once.
  It sets `transparent` only when opacity is below 1.0 and the display is not known to be uncomposited. Every
  downstream rule already keys on `transparent`: `window_opacity`, the panel fill, `clear_color` and the opacity
  notice.
- **#90.** `atlas.rs` becomes four files: glyph cache, font state, test font, tests. `jetty-pty`'s real-shell harness
  moves to `tests/common/shell.rs`, and the command-text tests move to a new `tests/shell_command_text.rs`, which
  gains the control-byte tests.

**Tech Stack:** Rust 2024 (toolchain pinned); eframe/egui-wgpu 0.38.0, wgpu 30.0.2; x11rb 0.13 (core protocol only:
`InternAtom`, `GetSelectionOwner`). No new dependency, no new feature.

**Spec** (the issues):
- #84: "the renderer can't tell an explicit cell background from the default one when their RGB values match … Fix:
  carry whether a background is explicit or default out of `Palette::resolve`." The issue names gruvbox-dark ANSI 0,
  solarized-dark ANSI 8 and solarized-light ANSI 15.
- #86: "When transparency is requested but the compositor gives an opaque surface, the default background is drawn
  dark. Read the surface's alpha mode and fall back to opacity 1.0."
- #403: "The window could clamp the grid it asks for to the rows the renderer can draw at the current cell size. Then
  the program sees a size that is fully shown."
- #90 (the open items): "the `$'\x01'` escape test in `jetty-pty` types the text, not a control byte", and "`atlas.rs`
  … split by task" (it is now 1053 lines).

**Binding:** `docs/engineering/standards.md` §1.3 (file size), §1.4 (hot path), §2, §3; ADR-0032 (glyph overhang,
unchanged).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| 1. How "explicit" travels (#84) | `build_cells` compares the tinted RGB with `palette.background` (`grid.rs:637`) | `resolve` returns `CellBg::{Default, Explicit}(Rgb)`. A cell gets its own fill when its background is `Explicit` or a selection or search tint changed it. A tint that changes nothing (a scheme whose selection colour equals its background) leaves the cell to the window, like its unselected neighbours. | Tinted-always-explicit: the selection would be opaque while drawn invisible. Or keep RGB equality: #84 stays. |
| 2. What tells the window it cannot show the desktop (#86) | Nothing; `transparent = opacity < 1.0` (`app/new.rs:91`) | The display's compositing: Wayland always composites; on X11 a compositing manager owns the selection `_NET_WM_CM_S<screen>` (EWMH). That is the case an alpha mode misses: X11 with no compositing manager. Checked once, at window open, bounded by `X_DEADLINE`. A failed check is `Unknown` and keeps today's behaviour. | The alpha mode alone needs an upstream egui change and misses X11 with no compositing manager. Replicating wgpu's adapter choice in a `native_adapter_selector` to see the surface means taking over GPU selection (#310's rule). |
| 3. What a window that cannot show the desktop does | n/a | It behaves exactly as a window opened opaque: drawn at 1.0, and a later opacity change shows the existing "Opacity takes effect in new windows." One `info` log line at open names the reason. | New notice wording needs `app/settings_dialog.rs` (in flight); the closing comment asks the owner for it. |
| 4. A compositor started or stopped after the window opened | n/a | Not watched. The decision at open holds, as the existing "a window opened opaque cannot turn transparent" rule already does. | Watching needs XFixes selection events on the session's connection: more machinery for a rare change. |
| 5. The grid clamp (#403) | None in the UI; the renderer draws the rows that fit (`pipeline/frame.rs:184`) | Clamp rows only, to `GridLimit::rows(cols, rows)`, at least 1, for every pane and the scratch terminal. The Overview preview is not clamped: it asks the server for no size. | Clamping cols too: the bound is per row, so it never helps. |
| 6. `atlas.rs` split (#90) | 1053 lines: about 497 of code and 525 of tests | `atlas.rs` keeps the types, limits and glyph cache. `atlas/fonts.rs` takes the font state (constructors, family choice, fallbacks, emoji, measuring). `atlas/test_font.rs` holds the bundled test font, re-exported at the old paths. The tests go to `atlas/tests.rs` and `atlas/fonts/tests.rs`. Each file stays under 400 lines. | One code file plus a test file: §3 says a test move alone is no split. |
| 7. Where the control-byte test goes (#90) | `tests/shell_integration.rs`, 869 lines | Split it first. The harness moves to `tests/common/shell.rs`, and the command-text tests move to `tests/shell_command_text.rs`, which gains the new tests. The bytes are SOH, ESC, BEL and DEL. ESC and BEL can each end an OSC, so they are the real risk. They are typed through quoted-insert in bash and zsh, and inserted by a test-only binding in fish. | Adding to an 869-line test file. Or testing 0x01 alone, which misses the OSC terminators. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh renderer-opacity` (`~/Solutions/jetty-renderer-opacity`,
  branch `plan/renderer-opacity`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit. Report counts ("Passed: N, Failed: 0").
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`fix(jetty-render): …`). Stage by path. Every commit carries `Refs #N`.
- Moves are moves: moved code keeps its body, and moved tests keep their names and assertions. A test count before
  and after each move is recorded in the ledger.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in a test. Nothing new on the render loop's
  per-frame path: `GridLimit::rows` is integer arithmetic, and the compositing check runs once, in `ClientApp::new`.
- Shared files, edited additively only (one line or one field each): `crates/jetty-ui/src/app.rs` (a field, a field
  doc, a `mod` line), `crates/jetty-render/src/lib.rs` and `crates/jetty-platform/src/lib.rs` (re-export lines).
- **Untouched:** this command prints nothing at every task. It covers the other wave-1 plans' paths and the in-flight
  `tab-bar-feedback` and `settings-profiles-editor` branches:

  ```
  git diff main...HEAD -- scripts tools apps crates/jetty-core crates/jetty-config crates/jetty-server \
    crates/jetty-vt crates/jetty-term crates/jetty-context crates/jetty-tray crates/jetty-dbus \
    crates/jetty-render/benches crates/jetty-platform/src/wayland \
    crates/jetty-ui/src/{shortcuts.rs,input_router.rs,pointer.rs,pointer,select_mode,menus.rs,menus,chrome.rs,chrome,elide.rs,new_button.rs,overview,tab_drag.rs,tabs.rs,tabs,workspaces.rs,settings_dialog.rs,settings_dialog,settings_state} \
    crates/jetty-ui/src/app/{pointer.rs,pointer,pointer_tests.rs,drags.rs,chrome.rs,activity.rs,windows.rs,overview_look_tests.rs,settings_dialog.rs,settings_dialog} \
    docs/user docs/adr docs/engineering docs/superpowers/specs
  ```
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings".

## Review Focus

1. **Opacity 1.0 draws the same pixels.** Cells with an explicit background equal to the scheme's now get a fill where
   they had none. The colour is the same, and the unfocused dim moves it toward the colour it already is. Task 1's
   test pins the instances, and the GPU smoke tests are the owner's (`scripts/check-ignored.sh`, NOT MEASURED here).
2. **A hung X server at window open.** The check fails within `X_DEADLINE`, gives `Unknown`, and the window opens with
   today's behaviour. Task 5 pins it against the fake server.
3. **The scratch terminal and split panes each clamp by their own columns.** Task 4 pins both.
4. **`--grid` asking for more rows than the limit.** `fit_grid` never matches, and it stops after `MAX_FIT_ATTEMPTS`
   with its existing warning. No screen reaches this; it is named in the #403 closing comment, not tested.
5. **ESC or BEL typed into a command line** must not end the `633;E` OSC early. Task 7 pins it in each shell.

## Already done (close or trim at landing)

- #90, "the font tests print 'skipped' and pass when the fonts are missing". The gate's tests now draw with the
  bundled `testdata/fonts/LiberationMono-Regular.ttf` (`atlas.rs:499` `TEST_FAMILY`, `:503` `include_bytes!`). A
  missing family fails the test (`atlas.rs:700-705`, `a_missing_family_fails_the_test`, `#[should_panic]`). Tests
  that need system fonts are `#[ignore = "needs …"]` (`atlas.rs:863`) and run in `scripts/check-ignored.sh`.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh` and stop if it is not green. Record the counts and the base sha.
- [ ] `git log --oneline aba7ddb1..main -- crates/jetty-render crates/jetty-platform/src/window.rs crates/jetty-platform/src/x11 crates/jetty-ui/src/app/{new.rs,panes.rs,headless.rs,options.rs} crates/jetty-pty/tests`.
      Read each commit listed and adjust the tasks with a ruling. Check whether either in-flight branch has landed
      (`git log main --oneline | grep -i -E 'tab bar|profiles editor'`). If one has, re-check the Untouched list
      against its files.
- [ ] Re-locate and record:
      - `grep -n 'bg == palette.background\|fn resolve\|fn rows_that_fit\|FrameMemory::new(device' crates/jetty-render/src/{grid.rs,color.rs,pipeline/frame.rs,pipeline/renderer.rs}`
        (`grid.rs:637`, `color.rs:164`, `frame.rs:184`, `renderer.rs:274` at aba7ddb1);
      - `grep -n 'let transparent\|set_opacity' crates/jetty-ui/src/app/new.rs` (`:91`, `:92`);
      - `grep -n 'grid_dims(px' crates/jetty-ui/src/app/panes.rs` (`:286`);
      - `wc -l crates/jetty-render/src/atlas.rs crates/jetty-pty/tests/shell_integration.rs` (1053, 869).

## Task 1: An explicit background stays opaque (#84)

- **Files:** Modify `crates/jetty-render/src/color.rs` and `crates/jetty-render/src/grid.rs` (`build_cells`,
  `colours_under_cursor`, the `mod` line, and the one test line `grid.rs:1533` that destructures `resolve`). Create
  `crates/jetty-render/src/grid/background_tests.rs`. `grid.rs`'s test module is about 975 lines, so new tests go to
  the new file.
- **Interfaces:**
  - `pub(crate) enum CellBg { Default(Rgb), Explicit(Rgb) }` in `color.rs`, with `pub(crate) fn rgb(self) -> Rgb`.
    Its doc states the rule: the window draws a `Default` background (translucent below opacity 1.0), and the cell
    draws an `Explicit` one, opaque.
  - `Palette::resolve(&self, s: &Style) -> (Rgb, CellBg)`. The doc gains the rule above. `ligature.rs:151`'s
    `let (fg, _)` is unchanged.
- **Tests:**
  - In `color.rs`, `a_background_is_default_only_when_the_cell_asks_for_the_default`. State: `Palette::new` over a
    `ColorScheme::default()` with `background = Rgb(1, 2, 3)`, `foreground = Rgb(10, 20, 30)` and
    `palette[0] = Rgb(1, 2, 3)`.
    - `bg: Default` gives `Default(Rgb(1, 2, 3))`.
    - `bg: Rgb(1, 2, 3)` gives `Explicit(Rgb(1, 2, 3))`.
    - `bg: Indexed(0)` gives `Explicit(Rgb(1, 2, 3))`.
    - `INVERSE` with both default gives `Explicit(Rgb(10, 20, 30))`.
    - `INVERSE` with `fg: Indexed(0)` gives `Explicit(Rgb(1, 2, 3))`.
    - `DIM` with both default gives `Default`.
    - Update the existing `color_resolution_indexed_and_default` assertion to `(Rgb(1, 2, 3), CellBg::Explicit(Rgb(10, 20, 30)))`.
  - In `grid/background_tests.rs`, `only_a_default_background_is_left_to_the_window`. State: `test_atlas(TEST_FAMILY)`
    and `RowCtx { ligatures: None, .. }`, as `ligatures_off_builds_identical_instances` builds them, plus a row of
    `DecodedCell`s built with `mixed_row.rs`'s `styled` helper. Assert on `RowLayers::bg[i]`:
    - a default cell gives `Instance::default()`;
    - `Rgb` equal to the background gives a `KIND_FILL` of `premul(background, 1.0)`, alpha 255, at the cell's rect;
    - an `INVERSE` default cell gives a fill in the foreground;
    - a selected default cell gives a fill in the selection tint.
  - Same file, `a_scheme_whose_ansi_colour_is_its_background_still_fills`. For each of `("gruvbox-dark", 0)`,
    `("solarized-dark", 8)` and `("solarized-light", 15)`, first assert the precondition
    `palette.color(Indexed(i), false) == palette.background`, so the test cannot go vacuous if a scheme changes. Then
    a cell with `bg: Indexed(i)` gets a fill.
  - Adversarial, same file: `a_wide_cell_fills_both_columns_and_its_spacer_nothing`. The cell is `WIDE` with an explicit
    background equal to the default: slot 0 is a fill `2 * m.w` wide, and the spacer's slot is empty.
  - Adversarial, same file: `a_tint_that_changes_nothing_leaves_the_cell_to_the_window`. A scheme whose `selection`
    equals its `background`, with the default cell selected, gives `Instance::default()`.
  - Show the grid tests failing once against today's comparison (they compile on `main`'s `build_cells`). Show the
    `color.rs` test failing once with `resolve` returning `Default` for any colour equal to the background.
- [ ] Write the tests and run `cargo test -p jetty-render --lib grid::background_tests color::`: they fail as named.
- [ ] Implement, then run `cargo test -p jetty-render --lib` and record the count. Untouched check, `scripts/check.sh`.
      Commit `fix(jetty-render): an explicit cell background stays opaque below full opacity` (`Refs #84`).

## Task 2: `atlas.rs` split by responsibility (#90)

- **Files:** Modify `crates/jetty-render/src/atlas.rs`. Create `src/atlas/fonts.rs`, `src/atlas/test_font.rs`,
  `src/atlas/tests.rs` and `src/atlas/fonts/tests.rs`.
- **Requirement:** a pure move (decision 6). `atlas.rs` keeps the module doc (updated to name the children), the
  constants, `truncate_cell_text`, `max_glyph_edge`, `glyph_box_ok`, `CellMetrics`, `GlyphInfo`, `Slot`, the `Atlas`
  struct, `epoch`, `take_rasterized`, `clear`, `cache_len`, `glyph`, `shape_cell`, `rasterize` and `impl RunShaper`.
  `fonts.rs` takes `new`, `with_font_db`, `with_locale_and_db`, `monospace_family`, `set_font`, `set_fallbacks`,
  `resolve_fallbacks`, `set_emoji_font`, `font_families`, `measure` and `family_used(_styled)`. A child module sees
  the parent's private fields, so no visibility widens. Check that with
  `git diff main...HEAD -- crates/jetty-render/src/atlas.rs | grep '^+.*pub'`: the only new `pub` lines are the
  re-exports. `crate::atlas::{TEST_FAMILY, TEST_FONT_DATA, test_font_db, test_atlas}` keep their paths through
  `#[cfg(test)] pub(crate) use test_font::…`. The tests split by what they exercise:
  - family choice, fallbacks, emoji font and `set_font` go to `fonts/tests.rs`, with `atlas_asking`, `atlas_with`
    and `atlas_for`;
  - glyphs, the cache, the box limits and the test font's own test go to `tests.rs`.
- [ ] Record `cargo test -p jetty-render --lib -- --list | grep -c ': test'` and the same with `--ignored`. Move.
      Both counts match, `wc -l` shows every new or kept file under 400, and `benches/` is untouched.
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-render --no-deps`, Untouched check, `scripts/check.sh`. Commit
      `refactor(jetty-render): the atlas splits into the glyph cache and the font state` (`Refs #90`).

## Task 3: `GridLimit` owns the rows a buffer can draw (#403, renderer)

- **Files:** Create `crates/jetty-render/src/pipeline/limit.rs`. Modify `pipeline.rs` (`mod limit;`,
  `pub use limit::GridLimit;`), `pipeline/frame.rs`, `pipeline/renderer.rs:274` and `lib.rs` (the re-export).
- **Interfaces:**
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct GridLimit { max_slots: u64 }`. Its doc: one instance
    buffer's slots on a device; the rows a grid draws are bounded by it.
  - `pub fn of_device(device: &wgpu::Device) -> Self` is `max_buffer_size / INSTANCE_SIZE`.
    `pub fn from_buffer_size(bytes: u64) -> Self` is for a device whose buffers hold at most `bytes`.
    `pub const NONE: Self` is `u64::MAX` slots (a window with no device: the headless one).
    `pub(crate) fn from_slots(max_slots: u64) -> Self`.
  - `pub fn rows(self, cols: u16, rows: u16) -> u16`: of a `cols` by `rows` grid, the rows one buffer draws. That is
    all of them, or as many as fit after the clear and the cursor's `CURSOR_SLOTS`. It is 0 when not one row fits,
    or when `cols` is 0. This is today's `rows_that_fit` arithmetic (`frame.rs:185-188`) without the log.
  - `FrameMemory` stores `limit: GridLimit` in place of `max_slots`. `FrameMemory::new(max_slots: u64)` keeps its
    signature, so `frame/tests.rs` (692 lines) and `eviction_tests.rs` are untouched. `rows_that_fit` calls
    `self.limit.rows` and keeps the once-per-episode `error` log. `GridRenderer::new` passes
    `GridLimit::of_device(device)` through a `pub(super) fn FrameMemory::with_limit(GridLimit)`.
- **Tests (in `limit.rs`):**
  - `the_rows_that_fit_match_the_planner`: `from_buffer_size(wgpu::Limits::default().max_buffer_size).rows(1000,
    1000) == 958`. That is the figure `a_grid_over_the_device_limit_draws_the_rows_that_fit` pins.
  - `a_grid_under_the_limit_keeps_every_row`: `rows(200, 50) == 50`, and `NONE.rows(u16::MAX, u16::MAX) == u16::MAX`.
  - Adversarial: a limit one slot short of a 4x3 grid gives 2. A limit below the clear, the cursor and one row gives
    0. `rows(0, 5) == 0` (no division by zero). A fit over `u16::MAX` rows gives `rows`, not a truncated count.
  - Show it failing once with `1 + CURSOR_SLOTS` dropped from the room.
- [ ] Write the tests, see them fail to compile, then implement. Run `cargo test -p jetty-render --lib pipeline::`:
      `frame::tests` passes unchanged. Untouched check, `scripts/check.sh`. Commit
      `refactor(jetty-render): one GridLimit decides the rows a buffer draws` (`Refs #403`).

## Task 4: A pane asks for no more rows than the renderer draws (#403, window)

- **Files:** Modify `crates/jetty-ui/src/app.rs` (the field `grid_limit: jetty_render::GridLimit`, its doc, and the
  line `#[cfg(test)] mod grid_limit_tests;`), `app/new.rs` (`GridLimit::of_device(&rs.device)`), `app/headless.rs`
  (`grid_limit: GridLimit::NONE` in `from_parts`; `Parts` is unchanged) and `app/panes.rs:286`. Create
  `app/grid_limit_tests.rs`.
- **Requirement:** in `pane_widgets`, `rows` becomes `self.grid_limit.rows(cols, rows).max(1)` before
  `resize_changed`. The doc says a size the renderer cannot draw whole is never asked for, and that the floor of 1
  matches `grid_dims`'s floor.
- **Tests (in `grid_limit_tests.rs`, using `ClientApp::for_test`, `split`, `with_scratch`, `term_view`, and
  `overview_tests`'s `pane_size`, `size_msgs` and `resize`):**
  - `a_pane_asks_for_the_rows_the_renderer_draws`. State: `split(Right, term(1), term(2))` with the scratch terminal
    shown, and `app.grid_limit = GridLimit::from_buffer_size(b)`. Choose `b` so that the split panes' natural rows
    exceed `limit.rows(pane cols, natural rows)`, and assert that precondition. After one frame, each `Resize` sent is
    `(cols, limit.rows(cols, natural))`: cols unchanged, rows strictly fewer.
  - Adversarial: the scratch terminal is wider than a split pane, so it fits fewer rows. Assert that its rows differ
    from the panes' rows.
  - Adversarial: with `GridLimit::NONE`, the sizes equal `pane_size`, as today.
  - Adversarial: `b` so small that not one row fits sends rows 1, never 0.
  - Show it failing once with the clamp line removed.
- [ ] Write the tests, see them fail, implement. Run `cargo test -p jetty-ui --lib app::`. Untouched check,
      `scripts/check.sh`. Commit `feat(jetty-ui): a pane asks for no more rows than the renderer draws`
      (`Fixes #403`).

## Task 5: The platform says whether the display composites (#86, platform)

- **Files:** Modify `crates/jetty-platform/src/window.rs`, `src/lib.rs` (the `window::` re-export line) and
  `src/x11/mod.rs` (`mod compositing;`, plus `#[cfg(test)] mod fake_server;`). Create `src/x11/compositing.rs`.
  Move `hung_server_tests.rs`'s `FakeServer`, `Answer`, `read_setup_request`, `answer_atoms`, `setup_reply`,
  `target` and `bounded` to a new `src/x11/fake_server.rs`; `hung_server_tests.rs` keeps its tests and only changes
  `use` lines. Its test count is unchanged.
- **Interfaces:**
  - `window.rs`: `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Compositing { Composited, NotComposited,
    Unknown }`. The doc says whether a translucent window shows what is behind it.
  - `pub fn compositing(window: &(impl HasDisplayHandle + HasWindowHandle)) -> Result<Compositing, PlatformError>`:
    - a Wayland display handle gives `Composited` (every Wayland compositor composites; no feature needed);
    - Xlib or XCB with feature `x11` gives `x11::compositing::composited(screen)`;
    - anything else, or X11 without the feature, gives `Unknown`.

    The doc states that it blocks at most `X_DEADLINE` on X11 and that it is called once, when the window opens.
  - `x11/compositing.rs`: `pub(crate) fn composited(screen: usize) -> Result<Compositing, PlatformError>` calls
    `composited_at(&Target::parse(None)?, screen, Instant::now() + X_DEADLINE)`. `composited_at` connects through
    `bounded::connect` (not `Link::open`, so no window is made). It interns `_NET_WM_CM_S<screen>` with
    `only_if_exists = true`. Atom 0 means no client ever named it, so `NotComposited`, and no further request is
    sent. Otherwise it sends `GetSelectionOwner`: owner 0 is `NotComposited`, anything else `Composited`.
- **Tests:** the fake server gains an answer that replies to `InternAtom` (opcode 16) with a given atom and to
  `GetSelectionOwner` (opcode 23) with a given owner, and records each interned name and each opcode received.
  - `an_owned_compositing_selection_composites`: atom 0x123, owner 0x400001 gives `Composited`, and the interned
    name is `_NET_WM_CM_S0`.
  - `an_unowned_selection_does_not_composite`: owner 0 gives `NotComposited`.
  - `an_atom_never_named_means_no_compositor`: atom 0 gives `NotComposited`, and opcode 23 was never sent.
  - `the_screen_names_the_selection`: screen 1 interns `_NET_WM_CM_S1`. The fake's setup gains a second screen for
    this test.
  - `a_hung_server_fails_within_the_deadline`: `Answer::SetupOnly` gives `Err` within `X_DEADLINE + MARGIN`.
  - In `window.rs`, `a_wayland_display_composites` builds handles from `WaylandDisplayHandle` (as
    `x11/mod.rs`'s tests build theirs) and gets `Composited`. Extend
    `a_window_no_implementation_serves_has_no_session` with `compositing(...) == Ok(Unknown)` for each display.
  - Show the failures once: invert the owner check; hard-code screen 0; send `GetSelectionOwner` for atom 0.
- [ ] Move the fake server; `cargo test -p jetty-platform --features x11 --lib x11::` keeps its count. Write the
      tests and see them fail. Implement. `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-platform --no-deps
      --features wayland,x11`. Untouched check, `scripts/check.sh`. Commit
      `feat(jetty-platform): the window asks whether its display composites` (`Refs #86`).

## Task 6: A window that cannot show the desktop draws opaque (#86, window)

- **Files:** Modify `crates/jetty-ui/src/app/options.rs`, `app/new.rs:91-92` and `app.rs` (the `transparent` field's
  doc only).
- **Interfaces:** `pub(crate) fn see_through(opacity: f32, compositing: Compositing) -> bool` in `options.rs`: true when
  `opacity < 1.0` and `compositing != NotComposited`. In `new.rs`:
  - `compositing` is `jetty_platform::compositing(cc)`; an `Err` is logged at `warn` and taken as `Unknown`.
  - `transparent = see_through(...)`, and `shared.set_opacity(if transparent { opacity } else { 1.0 })`.
  - When opacity is below 1.0 and `transparent` is false, log at `info`: "the display does not composite windows;
    drawing at opacity 1.0".
  - The field doc becomes: the window shows the desktop through its default background (opacity below 1.0 at start,
    on a display not known to lack compositing); it cannot change afterwards.
- **Tests (in `options.rs`'s `tests`):**
  - `only_a_display_that_may_composite_sees_through`:
    - `(0.8, Composited)` and `(0.8, Unknown)` give true;
    - `(0.8, NotComposited)` gives false;
    - `(1.0, Composited)` gives false;
    - `(f32::NAN, Composited)` gives false (NaN is not below 1.0, as the renderer reads it);
    - `(0.1, NotComposited)` gives false.
  - Show it failing once with the `compositing` check dropped.
- [ ] Write the test, see it fail, implement. Untouched check, `scripts/check.sh`. Commit
      `fix(jetty-ui): a window on a display that does not composite draws opaque` (`Refs #86`).
- [ ] **Sandboxed pixel check** (not in the gate; record the results in the ledger). Use a private `Xvfb :97 -screen 0
      1280x800x24` with no window manager. Use lavapipe: `WGPU_BACKEND=vulkan
      VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`. Unset `WAYLAND_DISPLAY`. Use temporary
      `XDG_RUNTIME_DIR` (0700), `XDG_STATE_HOME` and `XDG_CONFIG_HOME`, with `config.toml` holding
      `[window] opacity = 0.5`. Never use `:0` or the default socket, and stop only processes whose
      `/proc/<pid>/environ` shows the sandbox's `XDG_RUNTIME_DIR`.
      1. Launch `main`'s client. With python-xlib, read a root-window pixel inside the pane's default background
         (away from text). Expect about half the scheme's background, the bug. If it is not dark (for example, no
         32-bit visual), write NOT MEASURED in the ledger and in the #86 comment.
      2. Launch the branch's client: the pixel equals the scheme background.
      3. With a python-xlib window owning `_NET_WM_CM_S0` (a stand-in compositor), launch the branch's client again.
         The pixel is dark again: the selection drove the decision.

## Task 7: Real control bytes in a command line, in real shells (#90)

- **Files:** Modify `crates/jetty-pty/tests/shell_integration.rs` and `tests/common/mod.rs` (`pub mod shell;`).
  Create `tests/common/shell.rs` and `tests/shell_command_text.rs`.
- **Requirement:**
  - First a pure move (decision 7). Lines 17-234 (`STARTUP`, `STEP`, `program`, `Shell`, `launch*`, its `impl`,
    `Drop` and `str_of`) go to `common/shell.rs`, made `pub` where the tests call them; `common/mod.rs` already
    allows `dead_code`.
  - `command_lines` and the tests from `bash_ignoredups_reports_a_repeated_command` through
    `fish_multi_command_line_is_one_command` go to `shell_command_text.rs`.
  - The test count across `jetty-pty`'s test binaries is unchanged. Record `cargo test -p jetty-pty --tests --
    --list` before and after.
- **Tests (in `shell_command_text.rs`):** one per shell, `<shell>_e_text_carries_typed_control_bytes`.
  - Bash and zsh type `: a`, then for each byte quoted-insert (`\x16`) followed by the byte: `\x01`, then `b`;
    `\x1b`, then `c`; `\x07`, then `d`; `\x7f`, then `e`. Then `\r`. Use `:`, not `echo`: an echoed ESC would reach
    the terminal.
  - Fish's `config.fish` binds a key to `commandline -i` of the same bytes; the test types `: `, that key and `\r`.
    Check `fish --version` for the bind notation it accepts, and record it in the ledger.
  - Each test asserts that `command_lines` is exactly `[": a\u{1}b\u{1b}c\u{7}d\u{7f}e"]`. The harness's
    `Shell::run(line)` types `line` and `\r`, but it labels its wait with the typed bytes; add a `run_typed(bytes,
    label)` that differs only in that.
  - Show each failing once by deleting that shell's control-character loop in
    `crates/jetty-pty/shell-integration/{bash/jetty.bash:125-128, zsh/jetty-integration.zsh:67-70, fish/…/jetty-shell-integration.fish:54-59}`,
    then restore the script byte for byte (`git diff --exit-code -- crates/jetty-pty/shell-integration`).
- [ ] Move; the counts match. Write the tests, see each fail as named, restore. Untouched check, `scripts/check.sh`.
      Commit `test(jetty-pty): typed control bytes reach the command text in bash, zsh and fish` (`Refs #90`).

## Task 8: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Then `git log --oneline <old-base>..main --
      crates/jetty-render crates/jetty-platform crates/jetty-ui/src/app crates/jetty-pty/tests`, and re-read each
      change against this plan. Other wave-1 plans may have added `mod` lines to `app.rs` or re-exports to the two
      `lib.rs` files: keep both sides. Rebuild, then run `scripts/check.sh` with every count and the Untouched check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, the move counts, the pixel check's
      three readings and the fish version. Commit `docs(plans): the renderer opacity plan's ledger of rulings`
      (`Refs #84 #86 #90 #403`).
- [ ] Land: `scripts/land.sh` from the worktree prints `land: LANDED <sha> on main`.
- [ ] Issues, each with that sha:
      - `gh issue close 84 --comment "landed in <sha>: …"` (the `CellBg` rule, the test names);
      - `gh issue close 403 --comment "landed in <sha>: …"`, naming the untested `--grid` case (Review Focus 4);
      - `gh issue close 90 --comment "landed in <sha>: …"`: the atlas split, the control-byte tests, and the font
        tests found already fixed (the evidence above);
      - #86 stays open. Comment `landed in <sha>` with:
        - what the window now checks, and the pixel check's readings;
        - the owner's hand check: on X11 with no compositing manager (for example i3 without picom) and
          `opacity = 0.85`, the default background is the scheme's colour, not darker;
        - the gap: a surface with no transparent alpha mode on a compositing display (NVIDIA X11, NOT MEASURED),
          which needs an egui accessor for the alpha mode, an upstream PR the owner previews first;
        - two wording items: the "Opacity takes effect in new windows." notice on a non-compositing display, and a
          `docs/user/settings.md` sentence for the opacity row, both left for after `settings-profiles-editor` lands.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md`:
      - walk it section by section;
      - put the rules that shipped in module docs: `color.rs` (`CellBg`), `pipeline/limit.rs` and `window.rs`
        (`Compositing`) already hold them; check each with `grep`;
      - file nothing new beyond the #86 comment;
      - `git grep -n 2026-12-14-renderer-opacity` gives no live link;
      - delete the file, naming its last sha in the commit; land it with `scripts/land.sh`.
- [ ] Remove the worktree and the `plan/renderer-opacity` branch.
- [ ] Report: the ledger, the counts, the closed issues and the #86 owner check.

## Ledger of rulings

**Base and counts.** Base `ad473484` (rebased onto `39961f48` before Task 8; main had moved only in `jetty-tray`,
`jetty-dbus`, `apps/server` and docs). Task 0 gate: cargo Passed: 6210, Failed: 0, Ignored: 40; script tests Passed:
251, Failed: 0. Gate after the rebase and the final review's fixes: cargo Passed: 6265, Failed: 0, Ignored: 40; script
tests Passed: 251, Failed: 0. The Untouched command printed nothing after every task (the one deliberate exception is
the `docs/user` ruling below).

**Pre-flight.** Every line reference re-located as the plan states. `git log aba7ddb1..main` over the plan's paths
listed one commit, 71b5cf44 (the scratch height read through a getter), which touches no line the plan edits. Both
in-flight branches (`tab-bar-feedback`, `settings-profiles-editor`) had landed.

**Move counts.**
- Task 2 (`atlas.rs`): `jetty-render --lib` 122 tests and 8 ignored, before and after. Files: `atlas.rs` 304,
  `atlas/fonts.rs` 215, `atlas/test_font.rs` 34, `atlas/tests.rs` 224, `atlas/fonts/tests.rs` 307 lines.
- Task 5 (fake server): `jetty-platform --features x11 --lib x11::` 13 tests before and after (19 with the new ones).
- Task 7 (`jetty-pty` tests): `--tests -- --list` 146 before and after (149 with the new ones).

**Pixel check (Task 6).** Private `Xvfb :97`, no window manager, lavapipe, `opacity = 0.5`, crisp-dark background
`#1b1c1f` = (27,28,31), root pixel (640,400):
1. `main`'s client: (14,14,16), about half the background: the bug reproduces (Xvfb offers no 32-bit visual, yet the
   default background is drawn dark).
2. The branch's client: (27,28,31), the scheme's background; its log has "the display does not composite windows;
   drawing at opacity 1.0".
3. The branch's client with a stand-in owner of `_NET_WM_CM_S0`: (14,14,16), dark again, and no such log line: the
   selection drove the decision.

**Fish.** fish 4.9.3 accepts `bind ctrl-x 'commandline -i -- a\x01b\x1bc\x07d\x7fe'`; the test types `: `, 0x18 and
`\r`.

**Rulings** (what was decided, why, and the cost if wrong):
- The fake X server's setup takes a screen count, one by default, so the moved hung-server tests keep their bytes; only
  `the_screen_names_the_selection` asks for two. Cost: none (a test helper).
- Task 3's over-`u16::MAX` test went back for a fix although the review called it minor: it passed against a
  truncating cast, and the plan requires that case pinned. Cost: one test commit.
- Task 5's six minor review items went into one fix round (the untested `only_if_exists`, an avoidable `unsafe` on a
  dangling handle, a second fake screen for every test, a hard-coded deadline in a doc, a duplicated screen-number
  conversion, test tidiness). Cost: one commit.
- Task 6's commit carries a two-line `cfg_attr(not(feature = "x11"), allow(clippy::unnecessary_wraps))` on
  `compositing_of`, which Task 5's fix round needed for the Windows/macOS clippy step. It was not folded back into
  Task 5's commit, so that one commit fails `scripts/check.sh` on its own. Cost: a bisect step over that commit.
- Bash and zsh's control-byte tests wait for the drawn prompt before typing: until the line editor is up, the tty's
  LNEXT swallows `^V`. The zsh test uses `PS1='%% '` so its prompt does not depend on the user being root. Cost: none.
- `command_lines` lives in `tests/common/shell.rs`, since a test that stays in `shell_integration.rs` calls it. Cost:
  none.
- `docs/user/settings.md`'s sentence calling #84 "a known limit" is deleted, although `docs/user` is on the Untouched
  list: the list protected the `settings-profiles-editor` branch, which had landed, and the sentence stated a bug this
  branch fixes. The two #86 wording items (the notice on a display that does not composite, and the opacity row's
  sentence) stay with the owner, in the #86 comment. Cost: one line.
- The `--grid` case (Review Focus 4) is worded in the #403 comment as the code behaves: `fit_grid` compares the
  unclamped `grid_dims` with the target, so a window the window manager lets grow reports a fit while the pane asks
  for the clamped rows; `fit_grid` stops after `MAX_FIT_ATTEMPTS` only when the window manager refuses the size.
  Cost: none.
- A client forced onto X11 under a Wayland session, whose XWayland window manager does not own `_NET_WM_CM_S0`
  (NOT MEASURED for any compositor), would draw opaque although it could be translucent. It is named in the #86
  comment rather than filed, as the plan files nothing beyond that comment. Cost: the case is tracked inside #86.
- ADR-0038's list of the `window-session` exports does not name `compositing`: accepted ADR bodies are records, and
  `docs/adr` is on the Untouched list. Cost: the owner adds one line.

**Not measured here:** the GPU smoke tests (`scripts/check-ignored.sh`, the owner's); an opaque surface on a
compositing display (NVIDIA X11), the gap #86 stays open for.
