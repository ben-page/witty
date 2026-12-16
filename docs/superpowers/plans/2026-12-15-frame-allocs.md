# Per-Frame Allocations in the Chrome Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none. Nothing in this plan changes what the user sees. Two parts of #588 are dropped, with the
measurements; see the decisions table.

**Goal:** An idle frame's tab bar, menu bar and workspace picker lay out no text through egui and cost no allocation
per tab, per badge or per name (#573, #529, #595, #97's per-frame item). Settings > Profiles builds the draft's settings
once per change instead of once per frame (#588).

**Architecture:** one shared answer, not four caches.
- `crates/jetty-ui/src/kept_text.rs` keeps a laid-out galley for each text the chrome paints, for as long as each frame
  draws it. It is a thin layer over `LayoutCache`, which the activity panel and the consent dialog already use and which
  already notices when egui rebuilds its font atlas. `kept_text::paint` replaces `painter.text` call for call.
- The menu bar's badge painters are built once per font and colours and shared by `Arc`.
- A closed popup is not built.
- The settings dialog keeps one `DraftSnapshot`, keyed by the draft's revision.
- `jetty-platform`'s `conformance` feature gains a counting allocator, so tests can count a frame's allocations.

**Tech Stack:** Rust 1.100, edition 2024, egui 0.38. No new dependency, no protocol change, no environment variable.

**Spec:** the issues.
- #573: "Lay the glyph out once … and paint the galley." Titles and branch labels "already do the same".
- #529: each letter badge clones its look, boxes a closure and lays out its letter; the pill is measured up to twice a
  frame; `OverviewSizes::of` runs while the button is hidden.
- #595: the picker re-measures and re-cuts its name every frame. "Both results can be cached keyed by the name and the
  room's width."
- #97, only "Per-frame allocation in the tab bar and switcher". The rest of #97 belongs to context-cwd or stays open.
- #588: "cache by the draft's revision (and the width, rounded) where the result depends only on them."

**Binding:** `docs/engineering/standards.md` §1.4 ("No allocation per cell or per frame in steady state"), §1.3 (file
size), §2 (`unsafe`). The sites break a written rule, so no benchmark gates this plan; the allocation tests do.

## Already done (close or trim at landing)

- **#97, "the switcher's `selected_text` allocates".** Gone: the picker is no longer an egui `ComboBox`
  (`workspaces.rs:241-300`). What is left is #595.
- **#97, "cache label widths with the decorations".** Done: `TabBarCache::refresh` (`tabs/cache.rs:88`) measures titles
  and branch labels only when one, the font, the scale or the cap changes. Only the painting still allocates.
- **#529, "`OverviewSizes::of` runs while the button is hidden".** It lays nothing out on a hit
  (`overview_button.rs:84`), so it costs a lookup. Task 3 skips it anyway.

## What the probe measured

A scratch copy of 9d1090dc with a counting allocator, and the same copy with a prototype of Tasks 1 to 4. Counts are
allocations in one settled idle frame, egui's own included; "texts" is `num_galleys_in_cache()` after it, the distinct
texts laid out through egui. The counts are exact and repeat from frame to frame.

| Window | Today: allocations / texts | Prototype |
|---|---|---|
| 20 tabs, Scroll style, each with a branch and a status | 301 / 41 | 94 / 0 |
| 40 tabs, the same | 441 / 61 | 94 / 0 |
| 40 tabs, Wrap style | 460 / 61 | 113 / 0 |
| 2 tabs, letters shown | 172 / 23 | 91 / 0 |
| 2 tabs, `menus.hints = "never"` | 154 / 17 | 91 / 0 |
| 2 tabs, 3 terminals need you | 174 / 24 | 91 / 0 |
| 2 tabs, workspace picker, short name / 120-character name | 178 / 179 (25) | 91 / 91 (0) |

- **Per tab: 7 today.** Title 2, `×` 2, branch 2, and 1 for the tab's *closed* context menu. 0 after.
- **What is left** (about 91) is egui's: the pass itself, panels, `Ui` scopes, scroll areas and the six title buttons,
  and in Wrap style about 4 for each row. This plan does not touch it.
- **Nothing moved.** Every text's position, size, glyph positions, font and painted colour was identical before and
  after in 12 states (two styles, short and long name, at rest, a title hovered, a `×` hovered). 2,162 of jetty-ui's
  2,165 library tests passed. Two read a text's colour from its layout job (Task 2), and one asked for module docs.
- **Time**, for information: `frame/chrome_1_tab` went from 23 and 27 µs (two rounds) to 20 and 20, and
  `chrome_50_tabs` from 67 and 74 µs to 52 and 52. The machine was not quiet (load 7 to 10), so this is no verdict.
- **Settings > Profiles** with 8 profiles, release build: 159 µs and 909 allocations a frame for the list, 121 µs and
  710 for a profile's page. `candidate()` and `shortcut_texts` are 8 µs and 175 of those, `join_command` 8 more.

## What egui's own cache does, and does not, save

From the pinned source (epaint and egui 0.38.0):
- **Saves the layout.** `GalleyCache` (`epaint/src/text/galley_cache.rs`) keeps each galley drawn in the last pass,
  keyed by a hash of the whole `LayoutJob` and the scale.
- **Does not save making the job.** `Painter::text` (`egui/src/painter.rs:469`) calls `to_string()`, and
  `LayoutJob::simple` (`epaint/src/text/text_layout_types.rs:126`) allocates a one-section `Vec`: 2 allocations per text
  per frame on a hit, plus hashing the text and format.
- **The colour is in the key.** A title that changes colour under the pointer is laid out again, and so is every text
  after a theme change. A kept galley is laid out in `Color32::PLACEHOLDER` and takes its ink when painted.
- **There is no way to ask it without a job**, so a hit with no allocation needs a kept `Arc<Galley>`.
- **A kept galley can go stale.** `Fonts::begin_pass` clears the atlas when it is over 80% full or the text options
  change, and the old galley then points at other glyphs. `overview_button.rs:63-69` gives this as the reason not to
  keep galleys. `AtlasState` (`app/galley_cache.rs:43`) has since answered it.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| One cache or four | Three measure caches in egui's memory, one in `TabBarCache` | One, `kept_text`. It is about 100 lines, replaces `painter.text` one for one, and lets two of the measure caches go (`OverviewSizes`' and `new_button`'s). | Four keys and four answers to a cleared atlas, each to get right. |
| Who owns it | – | egui's memory (`ctx.data`), where the badge slot, the Overview button's sizes and the new-tab halves already live. No drawing function gains an argument. The window's frame starts and ends it. | A field on `ClientApp` passed down: `menu_bar` already takes 7 arguments, and nested menus and the dragged tab need it too. |
| The key | – | The text (or a caller's key), font size and family, room, and pixels per point. A 64-bit hash, as egui keys its own cache. **Not the colour.** | With the colour in it, each hover and theme change lays out again. |
| When it is dropped | – | An entry no frame drew last time goes, and everything goes when the atlas was rebuilt. A font or zoom change gives a new key. | A fixed capacity: one more number, and a 200-tab window could thrash it. |
| Its bound | – | What the last frame drew. | – |
| Cut names | The picker cuts each frame | `kept_text::cut` returns the galley, the width and **whether it was cut**. | #534's tooltips would compare strings each frame. |
| Closed popups (**not in the issues**) | Built each frame: 1 allocation for each tab, 4 for each menu title, 1 each for `▾` and the picker | Not built while closed and not clicked. Without it a tab still costs an allocation a frame, so #573's rule is not met. | Leaving it: the per-tab test cannot reach 0. |
| Counting allocations | The repo has no counter. Its "allocates nothing" tests compare buffer capacities (`key_tags/tests.rs:325`) or `Arc::ptr_eq` (`chrome/tests.rs:15`). | About 40 lines in `jetty-platform`, under its `conformance` feature: the one crate allowed `unsafe` (standards §2). Tests only; no shipped binary has it. | The `dhat` crate: a new dev-dependency, and it counts every thread, so parallel tests disturb each other. |
| #588: the candidate, the shortcut texts, the commands | Built every frame | Built once per revision. Also on the Shortcuts page (`shortcuts_page.rs:199`), which makes the same copy. | – |
| #588: `ProfileFields::text` | 3 allocations a frame on the probe's page | **Dropped.** Comparing with the profile each frame is what makes a field follow a reload or a reset. Keying it by revision adds a way to show stale text and saves under 1 µs of 121. | A second piece of state per field, for 3 short strings beside egui's 500 allocations. |
| #588: the Shortcut field's reserved space while resizing | About 80 questions laid out each frame of a drag | **Dropped.** It adds about 1.0 ms a frame (release), only on a profile's page in a window narrow enough to shrink the dialog. Rounding the width does not help: a drag changes it by about a point a frame. Rounding up would also reserve too little, and the row would move on a key press. | An estimate instead of a layout: the same risk. |
| What stays | – | Rows of an *open* menu or list, menu mode's breadcrumb, tooltips and a dragged tab's shapes. They are drawn only while open, and egui's row buttons allocate more than ours. | – |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh frame-allocs`, then `cd ~/Solutions/jetty-frame-allocs` or use
  absolute paths. Never the EnterWorktree tool (it stops for a permission prompt). Never commit on `main`.
- **Start only when chrome-colours, overview-polish and names-text have landed** (Task 0 checks).
- TDD. Show every new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, with counts ("Passed: N, Failed: 0"). It can take an hour here: between a task's
  commits the touched crates' tests, clippy, fmt and doc are enough. The full gate runs at each task's end and in
  `land.sh`.
- Conventional Commits, scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleeps as synchronisation in tests. `unsafe` only in `jetty-platform`, with a
  `// SAFETY:` comment.
- **Nothing visible changes.** A changed position, size or colour is a bug in the task, not a new expectation.
- The allocation tests compare two frames or ask for zero. They never pin egui's own total.
- A test file over about 400 lines is not grown: new tests go in the new files named below.
- Every file's `//!` docs name each module it declares (`layering/module_docs.rs` checks).
- **In flight beside this:** one server-lane session. workspace-moves may edit `workspaces.rs` and `app/workspaces.rs`.
  Keep edits there small, and rebase before landing. Next in this lane: x11-keys, which edits the key router only.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it at the end as "## Ledger of rulings".

## Review Focus

1. **The atlas is rebuilt while the window is open** (a page of CJK output fills it, or the system fonts arrive). The
   next frame's chrome must show the right glyphs. Pinned by `a_rebuilt_atlas_drops_every_kept_text`.
2. **A right-click on a tab, then a click elsewhere or on the tab.** The menu must open in that frame and close as
   today, though it is no longer built while closed. Pinned in Task 2.
3. **A menu open, the pointer moved to another title.** That menu opens instead, as today. Pinned by the existing hover
   tests in `menus/tests.rs` and `placement_tests.rs`.
4. **The theme or the zoom changes while the window is open.** New inks at once, new sizes at once. Pinned in Tasks 1
   and 3.
5. **A reload while a profile's page is open.** The shortcut texts and the candidate follow it that frame. Pinned by
   `a_reload_rebuilds_the_snapshot`.

---

## Task 0: Pre-flight

- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-ui/src/{tabs,menus,workspaces.rs,new_button.rs,elide.rs}
      crates/jetty-ui/src/app/{galley_cache,frame}.rs crates/jetty-ui/src/app/settings_dialog
      crates/jetty-ui/src/settings_dialog`. The three plans named above must be in it; stop if one is not.
- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts.
- [ ] Re-find the sites: `grep -rnE 'painter\.text\(|layout_no_wrap\(|Atom::paint|Popup::(menu|context_menu)\('
      crates/jetty-ui/src/{tabs,tabs.rs,menus,new_button.rs,workspaces.rs}`. At 9d1090dc they are `tabs/tab.rs:217, 225,
      300, 400`; `menus/bar.rs:118, 312, 353, 392`; `menus/pill.rs:45, 82`; `menus/overview_button.rs:99, 154, 170`;
      `new_button.rs:159, 277, 284, 307`; `workspaces.rs:333, 334` and the picker's popup; `tabs/cache.rs:288` (runs
      only on a change; leave it). Add new ones to the task that owns the file.
- [ ] Read how chrome-colours left the badge's ink (`entry_button`'s highlighted argument, `highlight_text`), and what
      names-text uses to know that a name was cut. Task 3 and the picker follow both.
- [ ] `cargo tree -i egui --depth 0` still says 0.38. If not, read `begin_pass`, `Painter::text` and `AtomKind::Paint`
      again in the new source.
- [ ] Write the drawing dump (not committed): a test that writes, for two tab styles, a short and a 120-character
      workspace name, and the pointer at rest, on a menu title and on a `×`, every text's string, position, size, font,
      painted colour and glyph positions. Run it now and after each of Tasks 2 to 4, and diff. No difference is allowed.

## Task 1: A counting allocator and kept text

**Files:**
- Create: `crates/jetty-platform/src/alloc_count.rs`, `crates/jetty-ui/src/kept_text.rs`,
  `crates/jetty-ui/src/kept_text/tests.rs`.
- Move: `crates/jetty-ui/src/app/galley_cache.rs` to `crates/jetty-ui/src/galley_cache.rs`.
- Modify: `crates/jetty-platform/src/lib.rs` (`conformance` exports it; the crate doc's list of `unsafe` items),
  `crates/jetty-ui/src/{lib,app,test_frame}.rs`, `app/frame.rs`, and the users of `galley_cache` (`app/activity.rs`,
  `app/activity/**`, `app/consent.rs`).

**Interfaces (produces):**
- `jetty_platform::conformance::CountingAllocator` (a unit struct, `GlobalAlloc` over `System`) and
  `fn allocations<T>(f: impl FnOnce() -> T) -> (T, u64)`. It counts `alloc`, `alloc_zeroed` and `realloc` made **on the
  calling thread** while `f` runs, and stops counting if `f` panics. A `const` thread-local `Cell`, read with
  `try_with`: the allocator must never allocate or panic.
- `jetty-ui`'s library tests install it: `#[cfg(test)] #[global_allocator]` in `test_frame.rs`.
- `AtlasState::of(ctx: &Context)`, no longer `&Ui`. `LayoutCache` and its tests are otherwise unchanged.
- In `kept_text`, all `pub(crate)`:

```rust
/// A text cut to a room: its galley, its width as the cut counts it, and whether anything was cut.
#[derive(Clone)]
pub(crate) struct CutText { pub galley: Arc<Galley>, pub width: f32, pub cut: bool }

pub(crate) fn begin_frame(ctx: &Context);
pub(crate) fn end_frame(ctx: &Context);
pub(crate) fn text(ctx: &Context, text: &str, font: &FontId) -> Arc<Galley>;
/// For a text that must be built (a count): `make` runs only when it is not kept.
pub(crate) fn keyed(ctx: &Context, key: impl Hash, font: &FontId, make: impl FnOnce() -> String) -> Arc<Galley>;
pub(crate) fn cut(ctx: &Context, text: &str, font: &FontId, room: f32, glyph: impl Fn(char) -> f32) -> CutText;
/// `Painter::text` for a kept text: the same rect, the same result.
pub(crate) fn paint(p: &Painter, pos: Pos2, align: Align2, text: &str, font: &FontId, ink: Color32) -> Rect;
pub(crate) fn paint_galley(p: &Painter, pos: Pos2, align: Align2, galley: Arc<Galley>, ink: Color32) -> Rect;
```

**Requirement:**
- The store is an `Arc<egui::mutex::Mutex<LayoutCache<CutText, u64>>>` in `ctx.data`. Do not hold `ctx.data` while
  laying out: a miss calls `ctx.fonts_mut`. The key is hashed by reference: a hit builds no `String`.
- A whole text's room is `f32::INFINITY`, and a `keyed` text hashes differently from a plain one that reads the same.
- `cut` uses `elide::elide_into`; `width` is the sum of `glyph` over what is shown.
- `ui_frame` (`app/frame.rs`) calls `begin_frame` just before `self.chrome(ui)`, after `install_when_ready` (which can
  swap the fonts in this very pass), and `end_frame` just before `self.frame_done`, after everything is drawn. The order
  is the correctness argument: the fill ratio noted at the end includes every glyph the frame added, so a rebuilt atlas
  always reads lower. Say so in the module doc.

- [ ] **Step 1: The counter.** Tests in `alloc_count.rs` (the crate's own test binary installs it too):
      `counts_what_this_thread_allocates` (a `Box` is 1, a `Vec` grown past its capacity is counted, a drop is 0),
      `another_threads_allocations_are_not_counted` (a thread allocates between two channel messages inside `f`),
      `a_panic_stops_the_count`. Break: a process-wide counter.
      Commit `test(jetty-platform): a counting allocator for allocation tests` (`Refs #573`).
- [ ] **Step 2: Move `galley_cache`.** A pure move plus `of(&Context)`; its tests pass unchanged in number. Commit
      `refactor(jetty-ui): the galley cache is the crate's, not the app's` (`Refs #573`).
- [ ] **Step 3: Failing tests for `kept_text`**, on `HeadlessUi::new` (`test_frame.rs`), each frame between
      `begin_frame` and `end_frame`:
  - `a_kept_text_is_laid_out_once`: in the third frame `text`, `keyed`, `cut` and `paint` each make 0 allocations, the
    galley is `Arc::ptr_eq` to the last frame's, `keyed`'s `make` panics if run, and `num_galleys_in_cache()` is 0.
    Break: evict at `begin_frame`.
  - `paint_places_a_text_as_egui_does`: for `""`, `"×"`, `"tab\u{301}"`, `"中文 👩‍👩‍👧"` and `"a\nb"`, every `Align2` and
    two fonts: the same rect, size and glyph positions as `Painter::text`.
  - `an_ink_is_not_a_new_layout`: two inks in one frame are one galley, each painted in its own colour.
  - `a_font_size_family_room_or_scale_is_a_new_layout`: the scale through `ctx.set_pixels_per_point`.
  - `a_rebuilt_atlas_drops_every_kept_text`, three ways: the global style's `font_hinting` flipped; a `set_fonts`; the
    atlas really overfilled (`max_texture_side: 1024`, large glyphs in many sizes drawn *after* the kept text, until the
    ratio passes 0.8). The kept glyphs' `uv_rect`s then equal a fresh layout's. Break: `begin_frame` ignores the atlas.
    For the third way alone, break: `end_frame` called before the large glyphs.
  - `only_what_the_last_frame_drew_is_kept`: 1,000 frames, each with a new title, leave 1 entry.
  - `a_cut_text_says_so`: exactly the room → not cut; one glyph more → cut, ends in `…`; room 0 → empty and cut; the
    empty text → not cut; a name that itself ends in `…` and fits → not cut. Break: judge by the last character.
- [ ] Implement; breaks; gate. Commit `perf(jetty-ui): chrome text is laid out once and kept while it is drawn`
      (`Refs #573 #529 #595`).

## Task 2: The tab bar (#573, #97)

**Files:** Modify `tabs/tab.rs`, `new_button.rs`, `menus/opening.rs`, `menus.rs`, `app.rs`. Create
`app/frame_alloc_tests.rs`.

**Interfaces (produces):** `menus::popup_wanted(response: &Response, id: egui::Id) -> bool` (in `opening.rs`): the
popup `id` of `response` is open, or this frame's click or secondary click may open it. A closed popup costs egui an
allocation to describe, so its callers return early.

**Requirement:**
- The title, the branch label and the `×` go through `kept_text::paint`. `TabBarCache` still owns the cut strings and
  the widths.
- `place_tab` asks `popup_wanted(&resp, Popup::default_response_id(&resp))` before it builds the context menu, its
  styles included.
- `new_tab_control`: both labels are kept; `text_halves` takes its widths from kept galleys and its cache in `ctx.data`
  goes; `list_menu` returns early when its popup is not wanted.

- [ ] **Step 1: Failing tests** (`app/frame_alloc_tests.rs`). The fixture `chrome_app(n, name, setup)` builds on
      `ClientApp::for_test()`, `chrome::install_fonts`, `tabs(..)` and `add_term`, as `with_tabs` does
      (`app/tab_bar_tests.rs:30`), and gives each terminal a context (repo and branch) and the status Working. It runs
      10 frames a 60th of a second apart, then measures one with `allocations`.
  - `a_tab_costs_no_allocation`: Scroll style, 20 and 40 tabs: equal counts. Today 301 and 441. Scroll because each Wrap
    row is an egui `Ui`.
  - `a_hovered_close_button_is_not_laid_out_again`: the pointer moves onto a `×`: the galley drawn there is
    `Arc::ptr_eq` to the one drawn at rest, painted in `strong`. Today the colour makes it another galley.
  - `a_tabs_menu_opens_on_the_click_that_asks_for_it`: a secondary click shows `Close Tab` in the same number of frames
    as before this task (record it first); a second secondary click on another tab moves it there; a primary click on
    the tab closes it; Escape closes it. Break: ask only `Popup::is_id_open`.
- [ ] Implement. `new_button.rs`'s `Rig::frame` (near `:613`) reads a text's colour from its layout job, which is
      `PLACEHOLDER` now: read the painted colour, as `Drawn::text_color` does. No expectation changes.
- [ ] Diff the drawing dump. Breaks; gate. Commit `perf(jetty-ui): a tab allocates nothing per frame`
      (`Refs #573 #97`).

## Task 3: The menu bar (#529)

**Files:** Create `menus/badge.rs` (`BadgeSlot`, `BadgeLook` and their constants move there; `bar.rs` is 432 lines).
Modify `menus/{bar,pill,overview_button,mode_view}.rs`, `menus.rs`, `app/frame_alloc_tests.rs`.

**Interfaces (produces):**
- `BadgeLook` keeps its methods. Inside, it holds an `Arc<BadgePaints>`: for each keycap of `KEYCAPS` and each way a
  badge is drawn (lit, faint, and faint on a highlighted row if chrome-colours added it) one shared
  `Arc<dyn Fn(&Ui, AtomPaintArgs) + Send + Sync>`. Kept in `ctx.data` while the slot (font and scale) and the
  `ChromeColors` are equal, as `menu_styles` is (`chrome.rs:301`).
- `labelled` puts a clone of that `Arc` in an `AtomKind::Paint` atom of the slot's size, which is what `Atom::paint`
  builds. Its label is `impl IntoAtoms`, so a title passes its kept galley and an entry its `&str`. A letter outside
  `KEYCAPS` keeps its room empty (a test already holds every letter to `a`-`z` and `0`-`9`).

**Requirement:**
- The letter is painted with `kept_text`, at paint time: the kept painters hold no galley, so a rebuilt atlas does not
  concern them.
- `title_menu` returns after adding the button unless its popup is wanted or the pointer is switching menus (hovered,
  not clicked, and another title's menu open). Test for the switch before building the `Popup`.
- `pill_width`, the pill's label and the Overview label use kept text. The count uses `keyed` on `count`, so
  `badge_text` runs only when the count changes.
- `OverviewSizes` is worked out from kept galleys, its `ctx.data` cache and the doc about not keeping galleys go, and it
  is not worked out while the button is hidden.

- [ ] **Step 1: Failing tests.**
  - In `badge.rs`: `painting_a_badge_allocates_nothing` (lit and faint, second frame) and
    `a_drawn_badge_costs_what_its_empty_room_costs` (`labelled` with `Faint` and with `Space`: equal counts).
    Break: `self.clone()` in a new closure.
  - In `badge.rs`: `new_colours_or_a_new_zoom_redraw_the_badges`: crisp-dark, then crisp-light, then another scale: the
    letter's ink, the keycap's fill and its size equal those of a context that started there. Break: key on the slot
    alone.
  - In `frame_alloc_tests.rs`: `the_letters_cost_no_allocation`: `menus.hints` Always and Never: equal counts (172 and
    154 today). `a_count_costs_no_allocation`: 0, 3, 99 and 100 terminals need you: equal counts, and 3 to 4 redraws the
    digit that frame.
  - In `bar.rs`: `a_closed_menu_costs_no_allocation`: a closed `title_menu` and a bare `ui.add` of the same button have
    equal counts. Today the menu costs 4 more.
- [ ] Implement. The existing `menus/tests.rs`, `placement_tests.rs` and `scroll_tests.rs` pass unchanged.
- [ ] Diff the drawing dump. Breaks; gate. Commits `refactor(jetty-ui): the menu letters' badges have their own module`,
      `perf(jetty-ui): the menu bar allocates nothing for its letters, pill and count` (`Refs #529`).

## Task 4: The workspace picker, and the whole bar (#595, #97)

**Files:** Modify `workspaces.rs`, `app/frame_alloc_tests.rs`.

**Requirement:**
- One private `picker_text(ui, name) -> CutText` calls `kept_text::cut` with the room `PICKER_MAX_W` less the picker's
  frame, plus the half point `paint_picker` adds today. `workspace_switcher_width` and `paint_picker` both call it, so
  the name is measured and cut once, when it changes.
- The width is `PICKER_MAX_W` when the name was cut, else the frame plus `width`, never over the maximum: the same
  numbers as today.
- The arrow is kept text. The list's popup is not built unless `popup_wanted`.

- [ ] **Step 1: Failing tests.**
  - `the_picker_costs_no_allocation` (`frame_alloc_tests.rs`): window mode (no picker), and single and switcher mode
    with `api` and with a 120-character name: five equal counts.
  - `the_picker_follows_its_name_and_font` (same file): a rename, a switch to another workspace and a zoom each give
    that frame the text and width of a window that started with them. Break: key without the scale.
  - `an_idle_window_lays_out_no_text_through_egui`: `num_galleys_in_cache() == 0` after a settled frame, for Scroll and
    Wrap style × the three window modes × hints Always and Never × Jetty mode on and off, with a cut name and 3
    terminals that need you, and once more with a chord modifier held (the letters lit). Today at least 17. This
    is the guard for the next `painter.text` someone adds to the bars; say so in its doc. Break: one `painter.text` in the pill.
- [ ] Implement. `the_picker_is_as_wide_as_its_name_and_arrow` and `a_long_workspace_name_is_capped` pass unchanged.
- [ ] Diff the drawing dump. Breaks; gate. Commit `perf(jetty-ui): the workspace picker measures and cuts its name once`
      (`Refs #595 #97`).

## Task 5: Settings > Profiles builds its settings once per change (#588)

**Files:** Create `settings_dialog/snapshot.rs` (pure, tests inside it) and
`app/settings_dialog/tests/profiles/frames.rs`. Modify `settings_dialog.rs`, `app/settings_dialog.rs`,
`app/settings_dialog/{profiles_page,profile_page,shortcuts_page}.rs`, `profile_page/shortcut.rs`.

**Interfaces (produces):**

```rust
/// What the pages read from a draft, built once per revision.
pub(crate) struct DraftSnapshot {
    pub candidate: Settings,
    /// Each profile's chord and what its row shows ([`shortcuts_shown`]).
    pub shortcuts: Vec<(Option<Chord>, String)>,
    /// Each profile's command as its row shows it; `None` for the user's shell.
    pub commands: Vec<Option<String>>,
}
/// The last snapshot and its revision; the dialog holds one.
#[derive(Default)]
pub(crate) struct SnapshotCache { /* Option<(u64, Rc<DraftSnapshot>)> */ }
impl SnapshotCache { pub(crate) fn get(&mut self, draft: &Draft) -> Rc<DraftSnapshot>; }
// app/settings_dialog.rs
impl SettingsDialog { pub(super) fn snapshot(&mut self) -> Rc<DraftSnapshot>; }
```

**Requirement:**
- `snapshot()` rebuilds when `Draft::revision()` differs from the one it was built for. The `Rc` lets a page read it
  while it changes the draft. A page takes it once, at its start: what `carry_out` checks against is the draft as drawn,
  as today.
- The list, a profile's page (`ShortcutRow` included) and the Shortcuts page's profile rows read it.
- The calls made per press or per change stay: `recorder/offer.rs`, `recheck_profile_fields`.
- Each `Draft` method that changes something bumps the revision. Check them all again: names-text or another session may
  have added one.

- [ ] **Step 1: Failing tests.**
  - `an_unchanged_draft_is_not_built_again` (`snapshot.rs`): the second call makes 0 allocations and is `Rc::ptr_eq`.
  - `every_change_rebuilds_the_snapshot`: after each of `set`, `set_freeing`, `set_profile`, `set_profile_freeing`,
    `set_shortcut_freeing`, `add_profile`, `duplicate_profile`, `move_profile` (each `ListOp`) and `rebase`, the
    snapshot equals one built afresh. Start from `base_list()` (`profiles.rs`'s `test_support`). Break: drop one
    `revision += 1`.
  - `a_reload_rebuilds_the_snapshot` (`frames.rs`, from `profiles_app(base())`): a reload that renames `Notes` and
    moves its chord shows both in the next frame, in the list and with its page open.
  - `a_frame_does_not_copy_the_settings` (`frames.rs`): two dialogs whose settings differ only in `[keys]` (0 and 20
    rebound actions, none of them a profile's chord) cost the same allocations for a settled frame, on the list and on a
    profile's page. Today the second costs more. Break: call `draft.candidate()` in the list.
- [ ] Implement; breaks; gate. Commit `perf(jetty-ui): the Profiles pages build the draft's settings once per change`
      (`Refs #588`).

## Task 6: Close the plan

- [ ] **Measure, for the record only** (no gate): `cargo bench -p jetty-ui --bench frame -- 'frame/chrome'` at the merge
      base and at the head, and the probe table's counts again. Write both in the ledger with the load average. A slower
      `chrome_*` outside noise is a stop: find out why.
- [ ] Standards §3 (benchmarks and measurement): one line naming `jetty_platform::conformance::allocations` as the way a
      test counts allocations. Commit `docs(standards): how a test counts allocations` (`Refs #573`).
- [ ] **Follow-ups.** Before landing, do those the work turned up that are closely related (these issues, the files
      changed here, what the reviews found in them), need no owner decision and take half a day or less. Defer only what
      needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or what
      is larger. File each deferred item as an issue and recommend it. Known now:
  - The Overview's rows, the palette's rows and the activity panel's rows still call `painter.text` each frame while
    they are open (`overview/rows/paint.rs`, `overview/{toolbar,preview}.rs`, `palette/view.rs`,
    `app/activity/panel.rs`). `kept_text` fits them. File it as a `perf` issue, with a count for each from
    `allocations`.
- [ ] **Rebase** onto `main`: `git log --oneline <old-base>..main -- crates/jetty-ui crates/jetty-platform`. Re-read
      anything that touched these files. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" into this file and commit it (`docs(plans): the frame-allocs plan's ledger`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for #573, #529, #595 and #588 (for #588
      name the two parts dropped and their measurements). #97 gets a comment: its per-frame item is done, with what was
      already done; list what is left by reading the issue again, since context-cwd closes other items.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: what egui's cache saves, the key, the bound and
      the begin/end order go to `kept_text.rs`'s module doc; why the field texts and the reserved space stay as they are
      goes to `ProfileFields::text`'s and `reserved_h`'s docs. `git grep -n 2026-12-15-frame-allocs`, delete the file,
      name the sha of its last version in the commit, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/frame-allocs` branch. Report the ledger, the counts before and
      after, and the issues filed.

## Ledger of rulings

Executed 2026-12-16 from 5d0dccb9, rebased onto 1f4ee2fa, landed by `scripts/land.sh`.

| # | Ruling, and why | Cost if wrong |
|---|---|---|
| R1 | Task 1 marked `kept_text` `expect(dead_code)` outside tests until its last caller, because clippy denies warnings. Gone since Task 4. | None. |
| R2 | `elide_into` returns whether it cut, from its own answer, instead of `kept_text::cut` comparing strings. | A signature. |
| R3 | Two shared painters for each keycap, lit and faint. The faint ink is still chosen at paint time from the widget's text colour. | None seen. |
| R4 | **The plan's "a rebuilt atlas always reads lower" is false.** The fill ratio counts whole rows, so at scale 1 a cleared atlas reads as full as the old one. `AtlasState` is now the galley egui's own cache holds for an empty job, compared by pointer; egui empties that cache at every rebuild. It fixed the consent dialog too. | `num_galleys_in_cache()` of an idle window is 1 (`MARKER_GALLEYS`), not 0. |
| R5 | The break "`end_frame` before the large glyphs" was dropped: with R4 nothing depends on that order. | None. |
| R6 | The drawing dump compares the colours of the glyphs' vertices, not of the layout's sections. egui fades a disabled row in the vertices and the fallback colour only, so ten faded letters differed in the old dump and not on screen. | A dump that misses a colour. |
| R7 | `menus/tests/highlight.rs` undoes that fade when a row is faded. Its expectations are unchanged and it still fails on its own bug. | A weaker test. |
| R8 | Allocation tests take the least of three settled frames: debug builds of egui share a lock between test threads, whose first wait may allocate (7 of 600 runs). | An allocation made in only some frames is not seen. |
| R9 | The break "key without the scale" was dropped for the picker's test: a zoom also empties the store. `kept_text`'s own test fails on it. | None. |
| R10 | Three follow-ups from the final review were done here: a pane's closed context menu, the commands pill, and tab widths measured before the system's fonts arrive (a bug, #696, shown by a test first). | Tabs with such characters change width once, when the fonts arrive. |
| R11 | The rows of the open Overview, palette and activity panel (#697) and the Shortcuts page's rows (#698) were filed, not done. | A later session loads the context again. |
| R12 | The same late-fonts gap in the Settings dialog, and the pill's tooltip text, were fixed here. | A row of an open dialog moves once, when the fonts arrive. |

Other findings: the tab menu's first row reads `Close`, not `Close Tab`. A reload that renames the profile whose page is
open closes that page.

**Allocations / texts in one settled frame** (texts without the marker; "before" is the probe at 9d1090dc, of which the
two Scroll rows were measured again at 5d0dccb9's code, and for Settings 6ed60fb3):

| Window | Before | After |
|---|---|---|
| 20 tabs, Scroll style, each with a branch and a status | 301 / 41 | 93 / 0 |
| 40 tabs, the same | 441 / 61 | 93 / 0 |
| 40 tabs, Wrap style | 460 / 61 | 108 / 0 |
| 2 tabs: letters shown, `never`, or 3 terminals need you | 172, 154, 174 / 23, 17, 24 | 90 / 0 |
| 2 tabs, workspace picker, short / 120-character name | 178 / 179 (25) | 90 / 90 (0) |
| Settings: the Profiles list / a profile's page | 497 / 632 | 395 / 532 |

**`frame/chrome` bench**, 1f4ee2fa against fa612371, two rounds, load 17 to 27, so rough: 1 tab 23.9 and 22.0 µs to 21.7
and 21.2; 50 tabs 67.7 and 66.4 µs to 56.7 and 53.7.

**Gate** at 27420592: `scripts/check.sh` Passed: 7502, Failed: 0, Ignored: 41.
