# Overview Polish Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags (one, with a default taken; it does not block):** in a window narrower than about 855 points the
Overview's toolbar takes two rows instead of one, and the list starts 40 points lower. Task 6 makes the screenshots.
Show them to the owner; a change of mind is a change of constants in one file.

**Goal:** The Overview tells same-named clones apart (#181), keeps every toolbar control inside its panel at every
width a window can have (#182), and says when a pasted search was cut, as the scrollback search bar does (#536). The
real gaps left in #122 are closed and the rest of that list is settled.

**Architecture:** all in `crates/jetty-ui`.
- `overview/model/labels.rs` (new, pure) names each repository or worktree: its own name, or, when another has the same
  name, the shortest end of its path that only it has.
- `overview/toolbar_layout.rs` (new, pure) places the toolbar's controls from the sheet's width alone: one, two or
  three rows. Nothing the user types, picks or toggles is an input, so nothing can move on a key press.
- `LineField` remembers that it dropped text. The search bar and the Overview's list each show one line from that.

**Tech Stack:** Rust 1.100, edition 2024, egui 0.38. No new dependency, no protocol change, no environment variable.

**Spec:** the issues.
- #181: "A workspace with terminals in two different clones that share a name … shows a single `jetty` with no branch,
  which looks like the one-repo layout. Expected: both are shown, distinguished somehow (e.g. a parent folder)".
- #182: "the toolbar's `Show: All` button runs past the panel's right edge … Expected: the toolbar wraps or shrinks so
  every control stays inside the panel."
- #536, owner's ruling of 2026-12-13: "keep the cap, and show a notice only when text was dropped." Done when text that
  `LineField` cuts "makes the search bar and the Overview's search box show a one-line notice that the pattern was cut
  at 4,096 bytes, with no notice when everything fit, and tests for both."
- #122: the list below, checked item by item.

**Binding:** product spec §7.6 and §7.10 ("Nor does anything move on a key press"), ADR-0021, ADR-0058;
`docs/engineering/standards.md` §1.3, §2, §3.

## #122, item by item (checked at 9d1090dc; paths under `crates/jetty-ui/src` unless given)

| Item | Verdict | Evidence or reason |
|---|---|---|
| Move to New or repo workspace | Done | `terminal_rows_offer_new_and_repo_workspace` (`overview/tests.rs`) |
| `selected_rect` stale; Alt+letter; paste and IME in the box; the key edges | Done | The comments of 2026-12-12; `an_input_method_commit_types_only_into_the_search_box_with_the_keys` |
| `--overview --cwd-from` ignored | Done | Refused: `apps/client/src/args.rs:148`, pinned by `overview_excludes_attach_options` |
| Reveal, then closing the window, relies on one frame | Done | `RevealWait::close_window` waits for the message (`raise.rs:138`, `open_elsewhere_closes_an_empty_window`); the exit waits for the write (`WRITE_EXIT_WAIT`, `app/connection.rs:22`) |
| `Popup::is_any_open` with a lingering id | Done | egui 0.38 drops a popup that was not shown in the last pass (`memory/mod.rs:837-844`) |
| Quiet heading's pointer test | Done | `a_click_in_the_toolbar_asks_for_a_repaint` clicks it and checks the fold |
| Tray whitelist negatives | Done | `end_workspace_`, `quit_all_` and `mark_all_seen_from_the_tray_is_ignored` (`jetty-server/tests/overview.rs`); every other message shares their one gate (`router/observers.rs`, `if tray.is_none()`) |
| `overlay.rs` over 400 lines; `too_many_arguments`; the `lower` closure; heading text in `list.rs` | Done | `overlay.rs` is 351 lines; a grep for each of the others finds nothing |
| Unwatch; the window glue | Done | `mute_toggles_attention` sends Unwatch; `app/overview_tests.rs` drives the real `ClientApp` |
| `select_next` from a row that cannot be selected; Mark Seen offered on New output and Failed, Unwatch on a watched row; a bare repo's label; filter plus fold | **Keep**, Task 5 | No test |
| `fit_right` and `fit` draw `…` outside their room | **Keep**, Task 5 | A defect at narrow widths: a title with no room still draws its `…` under the branch |
| Close button's pointer test | **Keep**, Task 3 | No test clicks it |
| A flood: the window holding the terminal also gets 10 | **Keep**, Task 5 | `program_notification_flood_is_capped_for_the_tray` ignores the window |
| An empty window's New Workspace with a launch | **Keep**, Task 5 | Every `SwitchWorkspace` in the server's tests has `launch: None` |
| `here` computed twice; the query trimmed twice; `raise.rs`'s tests inside the file | **Keep**, Tasks 1 and 2 | `model/workspace.rs`, `model.rs` (`matches`), `raise.rs:277`, `app/raise.rs:398` |
| Notices show under a filter that matches nothing | Drop | Wanted: a notice is about the whole list. `cut_notice_tests.rs` and crash-notice pin it |
| Row actions in window-modal dialogs | Drop | The design (`overview/dialogs.rs`): one dialog of each kind in the app |
| A double click on Quiet toggles twice | Drop | Two clicks, two toggles, as on every fold |
| A workspace with an empty name | Drop | No such workspace: new ones get a generated name, and renaming and restoring refuse an empty one (`lifecycle/workspaces.rs:81`, `restore.rs:325`) |
| `status_view`'s pass per status | Drop | Runs when the list is rebuilt, never per frame; one pass would be no clearer |
| The overlay test that re-checks old behaviour; "some test names overstate" | Drop | Neither is a gap, and no test is named |
| The Find chord also focuses the box | File | A feature: a second key for what Ctrl+F does, and Find is rebindable |

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #181: how clones are told apart (**visible**) | By name only | The shortest end of the path only that clone has: `work/jetty, forks/jetty`. A name nobody shares stays bare. What tells it apart comes first, so a cut at the end costs the least useful part. | Branch rules per path: two clones on `main` still look alike. The whole path: long, and mostly shared. |
| #181: three clones | – | Each by itself: `w/a/jetty, b/jetty, v/a/jetty`. | One depth for all lengthens the labels that need no help. |
| #181: compared with what (**visible**) | – | Headers: every repository in the Overview, whatever the filter or search hides. A card named `jetty-2` then says which clone it is, and a card named `jetty` that holds the other clone no longer reads as its own. Headings inside a card: that card's other headings. | Per card only: the bug as filed, but the two cards beside each other stay ambiguous. |
| #181: a very long path | – | A lengthened label is cut at 32 characters with `…`, unless the cut would make two labels equal. | Uncut, one 200-character folder pushes the second clone off the line, and the card again looks like one repo. |
| #181: worktrees of one repo | One repo (its id is the common git folder) | Unchanged. Their headings have the same fault (`/a/fix` and `/b/fix` both read `fix`; two clones give two `jetty` headings), so they get the same rule. | – |
| #181: workspace names | `jetty`, then `jetty-2` | No fault: always distinct (`repo_workspace_name`, `jetty-core/src/lifecycle/workspaces.rs:59`). | – |
| #181: tab bar, toast and row menu | Tab: a tint per repository, its path in the tooltip. Toast and menu: "Move to jetty workspace" | Not here. The tab bar draws no repo name. The toast and the menu name the repo where they mean a workspace that may be `jetty-2`; workspace-moves (server lane) fixes both, and needs no wire change: the offer already carries the repo id, and the window drops it. Task 7 files only the tab's accessible label. | Two sessions editing the same toast. |
| #182: wrap or shrink (**visible**) | Neither | Shrink the search box first, to 160 points; then wrap. Roomy rows beat squeezed ones. Two rows: search and Close, then Group by and Show. Three in a very narrow window: Show alone. | Shrinking only: labels vanish or are cut. A horizontal scroll hides controls. |
| #182: smallest supported width | None stated | The smallest window, 240 points (`app/options.rs:197`). Every control is inside the sheet there. From about 250 up every control is also inside the toolbar's own area. | Stopping at two rows fails in a window under about 455 points, a common tile. |
| #182: what may move the toolbar | Show's button changes width with the filter, under Left and Right | Nothing but the window's width. Show keeps the width of its longest label, and its place is kept while Group by is Status. | The toolbar or the list jumps under a key press (§7.10). |
| #182: keyboard order | Search, Group by, Show | Unchanged, and it is the reading order in each arrangement. Close stays out of it: Escape is the keyboard's way out. | – |
| #536: the copy | – | `Search text cut at 4,096 bytes; the rest is not searched.` The same in both places. | – |
| #536: where | – | Search bar: a second line in the bar, under the query, which does not move. Overview: a notice row at the top of the list, after the crash row and before the others: where the user looks when nothing matches. | Inside the box: no room at 160 points. Under the list: far from the box. |
| #536: when it goes | – | When the user deletes: Backspace, or Escape's clear. It stays while typed text still fits after a cut. It does not come back when the Overview is reopened. | Going on any edit hides it while text is missing from the middle of the pattern. Staying until the field is empty blames Jetty for what the user deleted. |
| #536: a character that does not fit whole | Left out, and nothing after it fits in | Kept. The notice shows though only 4,093 to 4,095 bytes are in the field: it names the limit. Dropped control characters (a copied line's newline) are not a cut. | A notice on every copied line. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh overview-polish`, then `cd ~/Solutions/jetty-overview-polish`
  (branch `plan/overview-polish`) or use absolute paths. Never the EnterWorktree tool: it stops for a permission prompt.
  Never commit on `main`.
- **Start only when chrome-colours and crash-notice have both landed** (Task 0 checks).
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, with counts reported ("Passed: N, Failed: 0"). It can take an hour on this shared
  machine: between commits the touched crates' tests, clippy, fmt and doc are enough. The full gate runs at each task's
  end and in `land.sh`.
- Conventional Commits, scope `jetty-ui` (`jetty-server` for its two tests), staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests. Labels are built when the list is rebuilt;
  the toolbar's layout is arithmetic on constants. Nothing new is measured or allocated per frame.
- Colours come from `ChromeColors` or a visual `apply_style_to` sets, never mixed in a painter.
- The copy above is exact.
- Every file's `//!` docs name each module it declares, or `the_module_docs_name_every_module` fails. `overview/mod.rs`
  and `app.rs` list their children.
- Text widths are only right with the chrome's fonts and style: a test that measures uses `crate::chrome::install_fonts`
  and `styled` (`app/overview_look_tests.rs`).
- **In flight beside this:** one server-lane session, perhaps context-cwd or workspace-moves. Files both may touch:
  `crates/jetty-server/tests/overview.rs`, `docs/user/workspaces.md`. Keep edits additive and rebase before landing.
  Next in this lane: names-text (menu and palette tooltips) and frame-allocs (tab bar, menu bar).
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it at the end as "## Ledger of rulings".

## Review Focus

1. **A copied log line with a trailing newline** that fits: no notice. At exactly 4,096 bytes plus the newline: still
   none. Pinned in Task 4.
2. **The grouping toggled from the keyboard in a narrow window.** The search box, Group by and the list's top stay where
   they are. Pinned in Task 3.
3. **A clone at the root of the disk, or a bare repo beside its checkout** (`/jetty`, `/x/proj.git` and `/x/proj`). Each
   still has its own label. Pinned in Task 2.
4. **A filter or search that hides one of the clones.** The other's label does not change. Pinned in Task 2.
5. **A short and narrow window.** Three toolbar rows leave the list little or no height below about 260 points. Nothing
   panics and no rect is inverted. Pinned in Task 3.

---

## Task 0: Pre-flight

- [ ] `git log --oneline main | grep -i 'chrome-colours\|crash-notice'` finds both plans' retiring commits, and
      `ls crates/jetty-ui/src/chrome/segmented.rs` and `git grep -n 'detail: Option<String>' crates/jetty-ui/src/overview`
      find their work. If not, stop.
- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-ui/src/overview crates/jetty-ui/src/app/overview*
      crates/jetty-ui/src/search* crates/jetty-ui/src/app/search.rs crates/jetty-ui/src/line_field.rs
      crates/jetty-ui/src/raise.rs crates/jetty-ui/src/app/raise.rs`. Read each diff; adjust tasks with a ruling.
- [ ] Re-locate: `grep -rn 'fn repo_line\|fn worktree_groups\|fn notices\|fn matches' crates/jetty-ui/src/overview`,
      `grep -n 'TOOLBAR_H\|fn layout' crates/jetty-ui/src/overview/frame.rs`, `grep -rn 'fn segmented' crates/jetty-ui/src`,
      `grep -rn 'warn_text' crates/jetty-ui/src/chrome` (it must be guarded on `popup` and `well`),
      `grep -rn '800' crates/jetty-ui/src/app/overview_look_tests.rs` (chrome-colours' overflow check, which Task 3
      replaces).
- [ ] Run the greps behind the #122 table's "Keep" rows once more; drop what has landed since.

## Task 1: Test files split before they grow (pure moves)

- **Files:** `raise.rs` → `raise/tests.rs`; `app/raise.rs` (1,596 lines, 397 of them code) → `app/raise/tests.rs`;
  `overview/tests.rs` (1,988 lines) → `overview/tests/repo.rs`, with the five `repo_line_*` tests, `contexts` and
  `single_worktree_workspace_has_no_group_row`. Leave every `insta` snapshot test where it is: a snapshot's file name
  holds its module path. Shared fixtures (`in_repo`, `in_named_repo`, `idle`, `ws`, `tab`, `view`) stay in `tests.rs`.
- **Requirement:** names and assertions unchanged. Equal counts before and after, each reported:
  `cargo test -p jetty-ui --lib raise::` and `cargo test -p jetty-ui --lib overview::tests`.
- [ ] Move, count, gate. Commits `refactor(jetty-ui): the raise tests load from their own files` and
      `refactor(jetty-ui): the Overview's repo-line tests have their own file` (`Refs #122`).

## Task 2: Two clones with one name are told apart (#181)

- **Files:** create `overview/model/labels.rs` (its unit tests inside it). Modify `overview/model.rs`,
  `overview/model/workspace.rs`, `overview/row_types.rs` (docs of `repo_line` and `Group::label`), `overview/tests.rs`
  (two fixtures), `overview/tests/repo.rs`.
- **Interfaces (produces), in `labels.rs`:**
  - `struct Named<'a> { name: &'a str, folder: Cow<'a, str> }`.
  - `fn distinct(items: &[Named<'_>]) -> Vec<String>`: one label per item, in order.
  - `struct RepoLabels<'a>`, with `RepoLabels::of(contexts: impl Iterator<Item = &'a ContextView>) -> Self` and
    `get<'s>(&'s self, c: &'s ContextView) -> &'s str`: one label per repository id (`ContextView::repo`), or the
    context's own `repo_name` for an id it does not hold.
  - `repo_line(ws_name: &str, contexts: &[&ContextView], labels: &RepoLabels<'_>) -> String`.
- **The rule, exactly** (checked on the cases below with a scratch model):
  1. A name no other item has is the label.
  2. Otherwise the label is the last *k* components of `folder`, joined by `/`, for the smallest *k* ≥ 1 that is not the
     end of another same-named item's folder. Compare whole components, never characters.
  3. If even the whole folder is the end of another's, the label is `folder` as it is, with its leading `/`.
  4. A label made by 2 or 3 longer than 32 characters keeps its first 31 and `…`. If that makes any two labels equal,
     none is cut.
- **A repository's folder** is its id without a trailing `/.git`, and with `/.git/modules/` read as `/` (a submodule's id
  is inside its parent's git folder). **A worktree's** is its root; its name is the root's last component. A context with
  no worktree uses the repository's name and folder.
- **Requirement:**
  - `repo_line` keeps its four cases, with two changes: "several repos" lists one label per repository *id*, and the repo
    is left out when its *label* is the workspace's name.
  - `rows` builds `RepoLabels` from every terminal of the whole view, scratch terminals included, for the workspace
    grouping only.
  - `worktree_groups` names its headings with `distinct` over that card's own worktrees.
  - In the same edit, `workspace_rows` computes `here` once, and `matches` no longer trims (`rows` already has).
- [ ] **Step 1: Failing unit tests** (`labels.rs`), as `(ids, labels)` tables:

  | Repository ids | Labels |
  |---|---|
  | `/home/u/work/jetty/.git`, `/home/u/forks/jetty/.git` | `work/jetty`, `forks/jetty` |
  | `/w/a/jetty/.git`, `/w/b/jetty/.git`, `/v/a/jetty/.git` | `w/a/jetty`, `b/jetty`, `v/a/jetty` |
  | `/jetty/.git`, `/work/jetty/.git` | `/jetty`, `work/jetty` |
  | `/x/proj.git`, `/x/proj/.git` | `proj.git`, `proj` |
  | `/a/jetty/.git/modules/sub`, `/b/jetty/.git/modules/sub` | `a/jetty/sub`, `b/jetty/sub` |
  | `/c/acme/platform/jetty/.git`, `/c/beta/platform/jetty/.git` | `acme/platform/jetty`, `beta/platform/jetty` |
  | `/a/jetty/.git`, `/a/jetty-old/.git`, `/b/rio/.git` | `jetty`, `jetty-old`, `rio` |

  - `a_long_label_is_cut_only_while_it_stays_distinct`: parents of 200 characters that differ at the first character
    (both cut to 32), then at the last (neither cut); a multi-byte parent is cut between characters.
  - `/b/xjetty` is no end of `/a/jetty`: components, not characters.
  - Breaks: compare by name only; compare with `str::ends_with`; drop rule 3.
- [ ] **Step 2: Failing model tests** (`tests/repo.rs`). `in_named_repo` builds `/src/<repo>/.git`; add a sibling fixture
      that takes the repository id.
  - `two_clones_with_one_name_are_both_shown`: one card with both → `work/jetty, forks/jetty`, and with `rio` between
    them, in order of first appearance.
  - `a_clone_in_another_card_is_named_too`: workspaces `jetty` and `jetty-2`, one clone each → `work/jetty · main` and
    `forks/jetty · main`. The same with the second hidden by a filter, then by a query. Break: build the labels from the
    card's contexts.
  - `worktrees_of_one_repo_are_one_repo`: three worktrees of one id → the bare name, or nothing in its own workspace.
  - `same_named_worktrees_get_distinct_headings`: `/a/fix` and `/b/fix` of one repo → headings `a/fix`, `b/fix`; two
    clones plus a linked worktree → three headings, the linked one bare.
  - `a_bare_repos_heading_is_its_name`: a context with no worktree beside one with → its heading is the repo's name
    (#122).
  - The existing `repo_line_*` assertions and `snapshot_grouped_by_worktree` stay as they are.
- [ ] Implement; breaks; gate. Commit `fix(jetty-ui): the Overview tells clones with the same name apart`
      (`Refs #181 #122`).

## Task 3: Every toolbar control stays inside the panel (#182)

- **Files:** create `overview/toolbar_layout.rs` (tests inside it) and `app/overview_toolbar_tests.rs`. Modify
  `overview/frame.rs`, `overview/toolbar.rs`, `overview/row_text.rs` (`show_label`), `overview/mod.rs`, `app.rs`,
  `app/overview_look_tests.rs` (drop the overflow check this replaces).
- **Interfaces (produces), in `toolbar_layout.rs`:**
  - `struct ToolbarParts { search: Rect, close: Rect, label: Option<Rect>, group: Rect, show: Rect }`. `label` is the
    words "Group by". `show` is set whatever the grouping.
  - `fn parts(area: Rect) -> ToolbarParts` and `fn height(width: f32) -> f32`. Both pure; `height` gives 32, 72 or 112
    (rows of 32, 8 apart).
  - Widths as constants: `CLOSE_W`, `LABEL_W`, `GROUP_W`, `SHOW_W`, `SEARCH_MIN = 160.0`, `SEARCH_MAX = 300.0`,
    `GAP = 20.0`. From Inter's metrics at 13.5 points they are about 57, 63, 162 and 150. Step 1 measures them.
- **The arrangements, by the toolbar's width, each threshold a sum of those constants:**

  | Rows | From about | Row 1 | Row 2 | Row 3 |
  |---|---|---|---|---|
  | 1 | 652 (a window 855 wide) | search, "Group by", the control, Show, Close at the right | – | – |
  | 2 | 332 (a window 455 wide) | search filling up to Close | "Group by" when it fits (from 395), the control, Show | – |
  | 3 | below | search filling up to Close | the control, with "Group by" when it fits | Show |

  On one row the search box takes 40% of the width, as today, but never more than is left beside the other controls.
- **Requirement:**
  - `frame::layout` takes the toolbar's height from `toolbar_layout::height(inner.width())`; what is under it moves down.
    Its signature stays.
  - `toolbar()` draws each control in its part's rect. `chrome::segmented` is drawn at `group`'s left. Close is at the
    right end of row 1 in every arrangement.
  - Show is `Button::new(name)` with the `▾` as its `right_text` and a `min_size` of `SHOW_W`, so its words stay put as
    the filter changes. `show_label` loses the `▾`.
  - With "Group by" left out, the segmented control gets that as its accessible label, if egui gives it one.
- [ ] **Step 1: Failing tests on the widths** (`app/overview_toolbar_tests.rs`), chrome fonts installed:
  - `each_toolbar_control_fits_the_width_kept_for_it`: draw each control at 1,200 points; its rect is no wider than its
    constant and at most 4 points narrower. For Show, loop over every `SHOW_FILTERS` entry. Set the constants from this.
    Break: `SHOW_W` set from `Show: All`.
- [ ] **Step 2: Failing layout tests** (`toolbar_layout.rs`), over every width from 160 to 1,400 by 1:
  - `the_parts_never_overlap_or_leave_the_toolbar`, from the width of the widest single control up.
  - `the_parts_read_in_the_keyboards_order`: search, group, show sorted by (top, left) follow `ToolbarItem::next` in the
    workspace grouping. Break: Show before Group by on row 2.
  - `a_wider_toolbar_never_has_more_rows`, and the search box is never under `SEARCH_MIN` on one row.
  - In `frame.rs`: `the_sheet_never_shrinks_as_the_window_grows` stays. Add: for every window from 240×160 to
    1,400×900, each rect of `layout` has a non-negative size and lies in the sheet.
- [ ] **Step 3: Failing drawn tests** (`app/overview_toolbar_tests.rs`, from `with_overview()` and `with_two_cards()`,
      with `FrameIn::screen`):
  - `every_toolbar_control_is_inside_the_sheet`: windows 1,200, 856, 854, 800, 535, 533, 456, 454, 320 and 240 points
    wide, in both groupings, with the filter on New output. Find Close, both segments and Show by their text
    (`button` in `app/test_support/frame.rs`) and the box by its `field` fill. Each is inside `layout(..).sheet`, and from
    250 up inside its toolbar. The same in a window with no workspace. Break: `height` returns 32.
  - `nothing_in_the_toolbar_moves_on_a_key`: at 1,200, 800 and 400 points, record every control's rect and the list's
    top, then: type 60 characters; paste 5,000; Backspace; Tab; step through every filter with Right; toggle the grouping
    with Space twice. After each frame they are equal, Show's rect compared while it is drawn. Break: drop Show's
    `min_size`; size the search box from what is drawn after it.
  - `a_click_on_close_closes_the_overview` (#122): the press and release on its rect send `SubscribeOverview { on: false }`;
    in a window with no workspace it closes the window. At 1,200 and 400 points.
  - `the_show_menu_opens_inside_a_narrow_window`: at 400 points, a click on Show opens its menu, all seven entries lie
    inside the window, and a click on `Failed` filters.
- [ ] Implement; breaks; gate. Commit `fix(jetty-ui): the Overview's toolbar wraps instead of leaving its panel`
      (`Refs #182 #122`).

## Task 4: A cut search says so (#536)

- **Files:** `line_field.rs`, `search.rs`, `app/search.rs`, `overview/{model,overlay,row_types}.rs`,
  `overview/list_state/options.rs`, `app/ime_field_tests.rs` (`bar_open` and `box_open` become `pub(super)`); create
  `app/cut_search_tests.rs`; `docs/user/keyboard.md`, `docs/user/notifications-and-tray.md`.
- **Interfaces (produces):**
  - `LineField::was_cut(&self) -> bool`. `insert` sets it when it stops before a character; an `insert` that fits leaves
    it. Backspace and `clear` unset it, also on an empty field. `insert`'s return value is unchanged.
  - `pub(crate) const SEARCH_CUT_NOTICE: &str` beside the bar's model in `search.rs`, with a compile-time
    `assert!(MAX_SEARCH_PATTERN == 4096)`, as `CUT_NOTICE` has (`overview/model.rs`).
  - `SearchBar::was_cut(&self) -> bool`.
  - `ListOptions::query_cut: bool`, false by default. `ListState::set_query(q, cut)`.
- **Requirement:**
  - `OverviewState::edit_query` hands the list the query when the text *or* `was_cut` changed. It still returns what the
    edit returned: Escape depends on that.
  - `rows` puts `Row::Notice { text: SEARCH_CUT_NOTICE, detail: None }` after the crash row and before the others, in both
    groupings.
  - The bar draws the notice under its row in `warn_fg_color`, on one line no wider than that row, cut with `…`.
  - A full box that gets one more character shows the row though its query did not change. The pin of a selected row goes
    with it (the options changed); say so in `query_cut`'s doc.
- [ ] **Step 1: Failing model tests** (`line_field.rs`), cap 8: `only_dropped_text_marks_the_field_cut`:
  - `"abcdefgh"` then `"\n"` → not cut. `"abcdefgh\r\n"` in one insert → not cut. `"abcdefghi"` → cut.
  - `"abcdef😀"` → text `abcdef`, cut; then `"g"` fits → still cut; Backspace → not cut.
  - Full by typing, then one more `Text` → cut, and `key` returns false.
  - `clear` → not cut; `with_text` over the cap → cut.
  - Breaks: compare lengths before filtering; unset on every insert.
- [ ] **Step 2: Failing tests through the window** (`app/cut_search_tests.rs`):
  - `a_cut_paste_shows_a_notice_in_the_search_bar` (`bar_open()`): a paste of 4,097 bytes draws the notice once, under the
    query, inside the bar's frame. One of 4,096 draws none, and neither does 4,096 with a newline. Alt+R and Enter keep
    it. Backspace removes it. An input method's `commit` that overflows shows it. Closing and reopening the bar shows
    none. Break: draw it from `bar.status`.
  - `the_notice_does_not_move_the_query`: the query's rect has the same top and right edge before and after the cut, both
    measured on a settled frame with a full-width query.
  - `a_cut_paste_shows_a_notice_in_the_overview` (`box_open()`, the paste asked for with the Paste chord as
    `box_paste_asked` does): the row is first, in both groupings; with the crash row set it is second. 4,096 bytes of
    `é` (2,048 of them) show none; one more shows it. Escape clears the query and the row. Closing and reopening the
    Overview keeps the query and shows none.
  - `a_full_box_that_drops_a_key_says_so`: 4,096 bytes typed, then `b`: the row appears though the query is unchanged.
    Break: sync only when `edit` returns true.
- [ ] Implement; breaks. Docs: one sentence in `keyboard.md`'s Search section and one in the Overview's **Search** bullet:
      a search holds at most 4,096 bytes, and a notice says when text was cut. Gate. Commit
      `feat(jetty-ui): a search that was cut at 4,096 bytes says so` (`Refs #536`).

## Task 5: What is left of #122

- **Files:** `overview/rows/paint.rs`, `overview/tests.rs` (module line), new `overview/tests/offers.rs`,
  `app/overview_toolbar_tests.rs` or a new `app/narrow_rows_tests.rs`, `crates/jetty-server/tests/overview.rs`.
- [ ] **Text stays in its room.** `fit` draws nothing when its room is narrower than `…`, and returns an empty rect at
      `x`. `fit_right` does the same at `end`.
  - Failing test, `row_texts_never_overlap_in_a_narrow_list`: `with_two_cards()` in windows 400 and 240 points wide, both
    groupings, `[overview] rows` at each value, one terminal with a 24-character branch, muted, status New output. No two
    texts of one row overlap, and every text is inside its row's rect.
  - Break: today's `fit`.
- [ ] **The model gaps** (`tests/offers.rs`, from `sample()` in `overview/tests.rs`):
  - `stepping_from_a_heading_lands_on_its_neighbour`: `select_next` from a `StatusHeader` and from a first-row notice, with
    deltas 1, 0 and -1. From a notice, -1 gives the first selectable row.
  - `mark_seen_is_offered_for_done_failed_and_new_output_only`: every `StatusView`.
  - `a_watched_terminal_offers_unwatch_and_mute`.
  - `a_folded_workspace_stays_folded_under_a_filter`: filter on, workspace folded → its header and no terminal; a filter
    nothing matches → no header; with a query as well → open.
  - Break each once (for example, offer Mark Seen for `Working`).
- [ ] **The two server tests** (`crates/jetty-server/tests/overview.rs`, additive):
  - In `program_notification_flood_is_capped_for_the_tray`, the window holding the terminal also has exactly 10 after a
    `sync`. Break: skip `allow_notification` for the holder.
  - `an_empty_window_starts_the_program_it_asked_for`: an empty window sends `SwitchWorkspace { to: NewWorkspace, launch:
    Some(..) }`; the spawned command is the launch's. Use the `ScriptedSpawner` and the `LaunchSpec` the launch tests in
    that crate already build (`git grep -n 'LaunchSpec' crates/jetty-server/tests`). Break: pass `None` on.
- [ ] Gate. Commits `fix(jetty-ui): a row's text never leaves its room in a narrow list`,
      `test(jetty-ui): the Overview's untested row offers and steps` and
      `test(jetty-server): the flood cap and an empty window's launch` (`Refs #122`).

## Task 6: Screenshots and the user guide

- [ ] `docs/user/notifications-and-tray.md`: the toolbar takes two or three rows in a narrow window; two clones with one
      name show the folder that tells them apart (`work/jetty · main`). Keep crash-notice's line as it is.
- [ ] **Screenshots for the owner**, before (the branch's merge base) and after, outside the repo, their absolute paths in
      the report. Never the owner's live socket; never keys on `:0`. Use `Xvfb :97`, the branch's own
      `target/debug/jetty`, and `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `XDG_CONFIG_HOME` in a fresh `mktemp -d`, with
      `WAYLAND_DISPLAY` unset. `--debug-action open_overview` and `--screenshot FILE MS` take the picture; XTEST sends
      keys on `:97`. Schemes: crisp-dark and crisp-light.
  1. The Overview by workspace in windows 1,280, 800, 460 and 300 points wide.
  2. Two clones named `jetty` in one card, then in two cards.
  3. The cut notice in the search bar and in the Overview.
- [ ] Commit `docs(user): the Overview in a narrow window, and clones with one name` (`Refs #181 #182`).

## Task 7: Close the plan

- [ ] **Follow-ups.** Before landing, do those the work turned up that are closely related (these issues, the files
      changed here, what the reviews found in them), need no owner decision and take half a day or less. Defer only what
      needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or what
      is larger. File each deferred item as an issue and recommend it. Known now:
  - "A tab's accessible label names two clones the same": `describe_tab` (`tabs/tab.rs`) says "repo jetty" for both.
    Do not file the toast's and the row menu's "Move to jetty workspace": the workspace-moves session fixes those.
  - "The Find chord goes to the Overview's search box" (#122's last feature).
- [ ] **Rebase** onto `main`: `git log --oneline <old-base>..main -- crates/jetty-ui crates/jetty-server/tests/overview.rs
      docs/user`. Re-read anything that touched these files. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" into this file and commit it (`docs(plans): the overview-polish plan's ledger`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for #181 (the label rule, and that headings
      and neighbouring cards follow it), #182 (the widths of each arrangement) and #536 (the copy, and when it goes). For
      #122, close it with the item table above in short form: done before, done here, dropped with the reason, and the
      number of the issue that holds the Find chord.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: the label rule to `labels.rs`'s module doc, the
      arrangements and "only the width moves the toolbar" to `toolbar_layout.rs`'s, when the notice goes to
      `LineField::was_cut`'s doc. Product spec §7.6's as-built note gains one line on narrow toolbars. `git grep -n
      2026-12-15-overview-polish`, delete the file, name the sha of its last version in the commit, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/overview-polish` branch. Report the ledger, the counts, the issues
      filed and the screenshots' paths.

## Ledger of rulings

Each: what was decided, why, and what it costs if wrong.

**Added to the plan**
- **#684 (the owner, 2026-12-15):** the Overview opens scrolled to the selected row. Built as "from the top, only as far
  as that row needs", so the notices show whenever the selection is in the first screenful. If wrong: centring the row
  is one line.
- **A window too small for a useful preview (under about 490 points wide) draws none.** What was drawn there was a
  20-point strip that ran 4 points past the sheet. The keys skip it, it marks nothing seen, and the server is not told
  of it, so it holds back no notification. If wrong: `PREVIEW_MIN` is one constant.

**Clones with one name (#181)**
- Two items in the same folder (a checkout and the inside of its own `.git`) are one place and keep the same label: two
  equal full paths would tell nothing apart. If wrong: two headings read the same, as before.
- A card's headings are named from all its tabs' terminals, hidden ones included, so a filter never renames one. If
  wrong: a heading is longer than the visible rows need.
- The 32-character cut stays all or nothing. If wrong: one odd pair leaves other labels long.

**The toolbar (#182)**
- The gaps stay as drawn before (24 points, and 8 after "Group by"), not 20, so a 1,280-point window does not change. One
  row needs a window 879 points wide and two rows 464, not about 855 and 455. If wrong: constants in one file.
- On one row the search box takes the width left beside the other controls, with no 40% rule: within 3 points of it at
  every width. If wrong: one line.
- At 240×160 points with no workspace, Show ends 3 points below the window. If wrong: a lower row height there.

**The cut search (#536)**
- A long paste into a short query still draws the search bar out of place for one frame, as before. If wrong: size the
  bar before it is placed.

**Opening (#684)**
- The focused terminal is remembered until something is selected, not until any row exists. If wrong: a cleared search
  selects another row.
- A list a few points high uses the opening up, and a wheel turn still being smoothed when the Overview is reopened
  moves the new list. If wrong: wait for a row's height; clear the smoothing on opening.

**Narrow rows (#122)**
- A row keeps room for its title (32 points) before its branch and marks: without it a narrow row showed no title. If
  wrong: one constant.
- When the window narrows while the keys are in the preview, they go to the list. If wrong: they could go nowhere.
- Mark Seen, a paste, a focus-out and a key release about another window's terminal name the undrawn preview around that
  one message, because the server takes them only for what the window shows (#691). If wrong: the server-side fix
  replaces it.
- A paste asks about its lines again while the preview's paste mode is not known. If wrong: one question too many.

**How the work was run**
- The small review findings of every task went into one fix round before the whole-branch review. If wrong: only order.
- Six repo-line tests moved, not five: the plan miscounted.

- The paste mode is also cleared when a previewed terminal joins a background tab of the window, though that can ask once
  without need: it errs toward asking. If wrong: remove one line.

**Counts.** Gate at the start (5d682c86): Passed: 7202, Failed: 0, ignored 41. At the end, rebased onto 7eb1dc1e: Passed:
7326, Failed: 0, ignored 41 (124 more; the context folder plan's tests are among them).

**Filed:** #689 (a tab's accessible label names two clones the same), #690 (the Find chord and the Overview's search box),
#691 (the server drops messages about a terminal no longer previewed).
