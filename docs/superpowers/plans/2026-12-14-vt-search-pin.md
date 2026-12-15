# VT Search and Pin Edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flag: #621 is the owner's call.** The plan recommends keeping jetty-vt's behaviour (after `?47l` the primary
is active, and SU there pushes into history) and recording it as two corpus cases. Task 5 implements that. It lands
only after the owner rules (closing task). No other decision here needs the owner: no protocol change, no new
dependency, no ADR.

**Goal:** A chunked search whose resume point is evicted goes on instead of answering "No matches" (#617). Two corpus
cases pin the search-from-edge and from-past-a-cell rulings (#619). A state-writer pin can excuse a field that a later
build carries (#620). The #621 ruling is recorded.

**Architecture:**
- jetty-server `query.rs`: `Work::Searching` knows whether its `from` is a resume point. When a resume point is gone,
  a forward search goes on from `Edge` under the same lock, at most `MAX_SEARCH_RESTARTS` times. A backward search
  answers `NotFound`. The query's own `from` gone, or any `OtherScreen`, still answers `Gone`.
- jetty-vt `state_vt`: each pin lists `excused` paths of `Observed`. The pin check walks every field, skips the
  excused paths, and fails on an excuse that matched nothing.
- vt-diff: a search step's `from` also takes `{ edge = true }` and `{ past = <row> }`. Corpus cases in
  `06-search.toml` and `04-altscreen.toml`; the reference engines' known failures in `tools/vt-reference`.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency. No protocol change (`PROTO_VERSION` unchanged).

**Spec:** the issues (filed by the vt-handoff session; its plan and ledger: `git show 7483085f:docs/superpowers/plans/2026-12-14-vt-handoff.md`).
- #617: a search from `SearchFrom::Edge` resumes `At` the point its last chunk reached. Under fast output that point
  can be evicted between chunks; the server answers `Gone` and the bar says "No matches" even when the text holds
  one. The suggested fix, in `Work::Searching`: when a resume `At` goes stale, a forward search continues from `Edge`
  and a backward one answers `NotFound`.
- #619: `docs/engineering/jetty-vt.md` § Queries and shell marks, "Rulings" (`:454-456`) says each ruling is a corpus
  case in `06-*.toml`. Two are pinned only by `crates/jetty-vt/tests/search/edges.rs`: a `from` past its row's last
  cell excludes nothing there, and `SearchFrom::Edge` starts outside the text. Wanted: corpus cases for both.
- #620: `pinned.rs` has no place to record a legitimate break ("a later build carrying state an older pin's build
  did not write", for example `last_printed`). Wanted: each `PINNED` entry gains `excused: &[&str]` of field names,
  the check skips them, and a test shows an excused field passing and an unexcused one failing.
- #621: `\x1b[?1049h\x1b[?47l\x1b[S` at 16x5. jetty-vt ends with one history row; rio-vt and alacritty with none.
  Wanted: decide what SU on the primary does after leaving the alternate screen with `?47l`, then fix jetty-vt or
  record the ruling with a corpus case.

**Already done (close or trim at landing):** none. Each item was checked live at f40bc55b.
- #617: `query.rs:353` answers every `Err` as `Gone`.
- #619: `grep -n 'edge\|past' tools/vt-diff/corpus/06-search.toml` prints nothing, and `spec/query.rs:145` (`at`)
  takes only `[row, col]` or a mark.
- #620: `PINNED: &[(&str, &str)]` (`pinned.rs:35`).
- #621: measured by the vt-handoff final review (its ledger, Task 9).
- #618's follow-ups (f19d3ba8, f40bc55b) already changed `search`'s signature and `Chunk`. This plan builds on them.

**Binding:** `docs/engineering/standards.md` §1.3 (file size), §1.4, §2; `docs/engineering/jetty-vt.md` § Scope and
ruling principles and § The conformance corpus; `docs/rules/process/specs-and-plans.md`; ADR-0059 (vt-reference).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| **#621 (owner's call)**: SU on the primary after `?1049h ?47l` | jetty-vt: `?47l` makes the primary active (the corpus case `alt_flags_follow_the_active_screen`), and SU with full margins pushes the top row into history (`su_scrolls_into_scrollback`, inventory decision 9). | **Keep it, and record it.** The difference is not about SU. rio-vt and alacritty implement only mode 1049 (`vte-0.15.0/src/ansi.rs:914`, `rio-vt-0.5.32/src/ansi/mode.rs:70`; `tools/vt-reference/known-failures.toml:26-39` already lists "ignores mode 47"). They stay on the alternate screen, which keeps no history. Every engine that implements 47 leaves the alternate screen on `?47l`, whichever mode entered it, and pushes SU's rows on the primary: xterm (`dpmodes` `srm_ALTBUF` → `FromAlternate`; `xtermScroll`'s `scroll_all_lines` needs `!screen->whichBuf`, both quoted in the corpus at fe8ad11), Ghostty c390e717 (`switchScreenMode` `.@"47"` switches to `.primary`; `scrollUp` "move[s] the scrolled out text into the scrollback"), kitty 87dddf22 (`TOGGLE_ALT_SCREEN_1` = 47; `screen_scroll`: `add_to_history = linebuf == main_linebuf && margin_top == 0`), VTE 5b91fc06 (`eXTERM_ALTBUF` reset → `switch_normal_screen`; `scroll_text_up` scrolls "with history"). On the merits: SU with full margins is the same row move as LF at the bottom, so both feed history. What SU scrolls off the primary is the user's text; pushing keeps it searchable and copyable, and dropping it loses it. Making history depend on how the alternate screen was entered or left would hide state in an old mode switch. | Ignoring `?47` (as the references do) breaks the state writer, whose handoff switches with `?47` (`jetty-vt.md:482-484`), and breaks xterm-r6-style terminfo (`smcup=\E7\E[?47h`). Not pushing SU's rows after a visit to the alternate screen silently loses primary text, and no engine does it. |
| #617: what a stale resume point means | Every error answers `Gone`. | Only a resume point (never the query's own `from`) gone with `QueryError::Gone`: forward → search on from `Edge(the resume point's screen)` in the same step, under the same lock; backward → `NotFound`. Eviction takes the oldest text, so nothing older than the resume point is held: forward skips nothing, and backward has nothing left. `OtherScreen` still answers `Gone`, so a search never jumps screens. The protocol's `Gone` ("the query's `from` names text the terminal no longer holds", `jetty-protocol/src/search.rs:89-90`) becomes exactly true. | Restarting in the next step: one more lock and more output between the steps. Answering at the bar (jetty-ui): the bar cannot tell a stale resume from a stale start. |
| #617: a flood that keeps evicting the resume point | It ends at once with `Gone`. | At most `MAX_SEARCH_RESTARTS = 4` restarts per search; one more stale resume answers `NotFound`. Queries are answered in order (`session/queries.rs:1-7`), so a search with no bound would hold back the window's selections and link lookups while output outruns the 512-row step. A restart only happens when output outran the scan, so 4 lets a burst pass. | No cap: a sustained flood blocks the window's later queries until output stops. `Gone` at the cap: the same bar text, and it misstates the cause. |
| #620: what an excuse names | — | A path as the pin check's failure prints it (`last_printed`, `primary.saved`, `primary.rows[3]`). It covers that path and the paths under it (the next character is `.` or `[`), never a longer name (`cursor` does not cover `cursor_style`). An excuse that matched no difference in the pin's checks fails the test, so a stale excuse cannot hide a later break. Each excuse carries a `//` comment naming the build and the reason. | Top-level names only: an excuse for one saved cursor would hide the whole screen. Allowing unused excuses: they hide future breaks. |
| #619: how a case names the two starts | The format has only `[row, col]` or a mark. | A search's `from` also takes `{ edge = true }` (the active screen's edge) and `{ past = <row> }` (one past that row's last cell, valid only on a row that ends its line). Tables cannot collide with mark names; other queries reject them. | `from = "edge"`: a mark named `edge` would be ambiguous. Separate keys: three mutually exclusive keys on one step. |
| Test files over ~400 lines | `tools/vt-diff/src/spec/tests.rs` is 662 lines. | Split first (Task 3), a pure move. jetty-server's new tests go in a new `query/tests/resume.rs`, because `query/tests/search.rs` (226 lines) would pass 400. | Adding to an oversized file. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh vt-search-pin`, then `cd ~/Solutions/jetty-vt-search-pin`
  or use absolute paths (branch `plan/vt-search-pin`). Never the EnterWorktree tool: it stops for a permission
  prompt. Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts reported ("Passed: N, Failed: 0").
  A full gate takes up to an hour on this shared machine. Between commits, running the touched crates' tests,
  clippy, fmt and doc is enough (`cargo test -p <crate>`, `cargo clippy -p <crate> --all-targets -- -D warnings`). The
  full gate runs at each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-server`, `jetty-vt`, `vt-diff`, `vt-reference`, `plans`), staged by
  path, each carrying `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in a test. Nothing blocks a PTY read loop or the
  render loop: a search step stays one bounded chunk per lock, and a restart reads no more than one more chunk.
- `scripts/check-vt-reference.sh` (slow, outside `check.sh`) runs at the end of Task 5 and after the rebase: the
  corpus and vt-diff's `spec` API change.
- Shared file `docs/engineering/jetty-vt.md`: only the sentence at `:531-533` changes (Task 2). The docs batch (#497)
  will split this file; keep the edit to that one spot.
- **Untouched** (other wave-2 plans' files). At every task this prints nothing:
  `git diff main...HEAD -- crates/jetty-protocol crates/jetty-ui crates/jetty-server/src/session.rs
  crates/jetty-server/src/session crates/jetty-server/src/router apps`.
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file under
  "## Ledger of rulings".

## Review Focus

1. **A sustained flood during a forward search.** It ends within `MAX_SEARCH_RESTARTS + 2` steps, and the window's
   later queries are not held. Task 1's `a_flood_ends_the_search_after_the_restart_cap`.
2. **The alternate screen entered between two chunks.** The search answers `Gone`; it never restarts on the other
   screen, and never answers `NotFound` for a screen it could not read. Task 1.
3. **An excuse wider than its field.** The `cursor`/`cursor_style` prefix, and an excused row that stops the walk
   before a later differing row. Task 2.
4. **`{ past = row }` on a soft-wrapped row.** One past the last cell there is the next row's first cell, which a
   search would exclude. The adapter refuses it (`None`). Task 4's adapter test.
5. **A primary scroll region carried back by `?47l`.** A region whose bottom margin is set feeds no history
   (decision 9), however the primary became active. Task 5's second case.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-server/src/query.rs crates/jetty-server/src/query
      crates/jetty-term/src/query.rs crates/jetty-vt/src/state_vt crates/jetty-vt/testdata tools/vt-diff
      tools/vt-reference docs/engineering/jetty-vt.md`. Read each diff and adjust the tasks with a ruling.
- [ ] Re-locate what the plan cites, and record the lines:
      `grep -n 'Searching\|fn step\|fn prepare\|QUERY_BUDGET_ROWS' crates/jetty-server/src/query.rs`;
      `grep -n 'pub enum QueryError' -A10 crates/jetty-term/src/query.rs` (still `Gone`, `OtherScreen`, non-exhaustive);
      `grep -n 'const PINNED\|fn every_pin' crates/jetty-vt/src/state_vt/tests/pinned.rs`;
      `grep -n 'fn first_difference\|fn rows_difference\|assert_eq!(want' crates/jetty-vt/src/state_vt/observe/asserts.rs`;
      `grep -n 'fn at(\|struct RawSearch\|Search {' tools/vt-diff/src/spec/query.rs`;
      `wc -l tools/vt-diff/src/spec/tests.rs crates/jetty-server/src/query/tests/search.rs`.

## Task 1: A stale resume point goes on or ends (jetty-server, #617)

- **Files:** `crates/jetty-server/src/query.rs` (module doc `:1-9`, `Work::Searching` `:84-85`, `prepare` `:276-283`,
  `step`'s `Searching` arm `:343-354`); `query/tests.rs` (append `mod resume;` after `mod search;`, `:283`); create
  `query/tests/resume.rs`.
- **Interfaces:**
  - `pub(crate) const MAX_SEARCH_RESTARTS: usize = 4;` with a doc saying why (the flood row of the table).
  - `Work::Searching { search: Search, from: SearchFrom, direction: jetty_protocol::Direction, resumed: bool,
    restarts: usize }`. `prepare` sets `direction` from `query.direction`; `resumed` starts `false` and becomes `true`
    at the first `More`.
  - In `step`, `search_chunk`'s `Err` while `resumed`:
    - `QueryError::Gone`, forward, `restarts < MAX_SEARCH_RESTARTS`: `from = SearchFrom::Edge(<the resume Pos's
      screen>)`, `resumed = false`, `restarts += 1`, and search again in this step under the same lock;
    - `Gone`, forward, at the cap → `NotFound`;
    - `Gone`, backward → `NotFound`.
    Every other `Err` (not resumed, `OtherScreen`, or a future variant) → `Gone`.
  - The module doc and `step`'s doc state the rule in one sentence each.
- **Tests (`query/tests/resume.rs`):** state from `with_history(2000)` (`query/tests.rs:43`: 20x5, history cap 1000,
  1000-row history full). Step one lock at a time with `Guard::take` (`:13`) between `state.feed` calls. A local
  `flood(&mut state, rows)` feeds filler lines that hold no needle.
  - `a_forward_search_whose_resume_point_is_evicted_goes_on_from_the_oldest_row`: feed `needle\r\n` plus a few
    filler lines. Search forward from `Edge(Primary)`: one step answers `None`. `flood(600)` evicts the resume point.
    Stepping on answers `Found(r)`, where `r` equals what a fresh `run` from `Edge` finds on the flooded state.
    Break: restore `Err(_) => Gone`.
  - `a_match_in_the_oldest_row_after_the_eviction_is_found`: place the needle so that, after the flood, it is the
    oldest held row, at column 0. Expect `Found` at `state.oldest()`. Break: restart from `At(state.oldest())`, which
    excludes that cell.
  - `a_backward_search_whose_resume_point_is_evicted_is_not_found`: search backward from `Edge` for the oldest held
    line's text. One step, `flood(600)`, then `NotFound`. Break: `Gone`.
  - `the_querys_own_from_evicted_is_still_gone`: forward from `At(state.oldest())`. `flood(600)` before the first
    step, then `Gone`. Break: treat the first step's `from` as a resume point.
  - `a_resume_point_on_a_screen_left_answers_gone`: backward from `Edge(Primary)`, one step, feed `\x1b[?1049h`,
    then `Gone`. Break: treat `OtherScreen` as stale (the answer becomes `NotFound`).
  - `a_flood_ends_the_search_after_the_restart_cap`: forward from `Edge` for a pattern the text never holds. Loop at
    most 50 times: step, then `flood(600)`. Expect `NotFound` after exactly `MAX_SEARCH_RESTARTS + 2` steps. Break:
    drop the cap; the loop's bound fails the test.
- [ ] Red, implement, show each break, `cargo test -p jetty-server query::`, the untouched check, then
      `scripts/check.sh`. Commit `fix(jetty-server): a search whose resume point is evicted goes on or ends, not Gone`
      (`Refs #617`).

## Task 2: A pin can excuse a field a later build carries (jetty-vt, #620)

- **Files:** `crates/jetty-vt/src/state_vt/observe/asserts.rs` (`first_difference` `:99`, `rows_difference` `:155`,
  `differs` `:216`, the backstop `assert_eq!` in `assert_observed_the_same` `:80-95`); `observe.rs` (re-export,
  `:25`); `state_vt/tests/pinned.rs`; `docs/engineering/jetty-vt.md:531-533`.
- **Interfaces:**
  - `pub(crate) struct Excusal { pub(crate) first: Option<String>, pub(crate) used: BTreeSet<String> }`: the first
    difference no excuse covers, and the excuses that covered one.
  - `pub(crate) fn differences_excusing(want: &Observed, got: &Observed, excused: &[&str]) -> Excusal`. It walks the
    same paths as `first_difference`, in the same order. An excused difference is recorded in `used`, and the walk
    goes on: rows are found with `find_map`, so a covered row never stops the walk. With `excused` empty it equals
    today's `first_difference`.
  - `pub(crate) fn assert_observe_the_same_excusing(source, target, input, written, note, excused: &[&str]) ->
    BTreeSet<String>`: panics as `assert_observe_the_same_noting` does on `first`. It keeps the backstop `assert_eq!`
    only when `used` is empty, and returns `used`.
  - `pinned.rs`: `struct Pin { date: &'static str, text: &'static str, excused: &'static [&'static str] }`, and
    `PINNED: &[Pin]`. The 2026-12-14 pin has `excused: &[]`. `every_pin_restores_as_this_build_reads_its_input` uses
    the excusing assert for both checks and unions their `used`. Any excuse not in that union fails: "the pin of
    {date} excuses {name}, which this build restores the same: remove the excuse". `PINNED`'s doc says what an
    excuse names, that it needs a comment, and that a pin is never deleted.
  - `jetty-vt.md:531-533`: the exception is "listed in that pin's `excused` in `state_vt/tests/pinned.rs`, with the
    build and the reason; an excuse that no longer matches a difference fails the check".
- **Tests (`pinned.rs`):** state from `fed(&small(), ..)` (`state_vt/tests.rs:16`), which returns an `Observed`.
  - `an_excused_field_passes_and_an_unexcused_one_fails`: `fed("a")` against `fed("a\x1b]2;t\x1b\\")`. With
    `["titles"]`: `first == None`, `used == {"titles"}`. With `[]`: `first` starts with `titles`.
  - Adversarial:
    - `["cursor"]` against a `cursor_style` difference (`\x1b[5 q`): `first` names `cursor_style`, and `used` is
      empty.
    - `["primary.rows[0]"]` with rows 0 and 1 both differing (`"a\r\nb"` against `"x\r\ny"`): `first` names
      `primary.rows[1]`. Break: keep `find` in `rows_difference`.
    - `["primary"]` with the primary's rows and `titles` both differing: `first` names `titles`.
    - Identical observations with `["titles"]`: `used` is empty, which the pin test's stale-excuse check rejects.
  - The three existing pin tests pass unchanged in name and assertion.
- [ ] Red, implement, show the break, `cargo test -p jetty-vt state_vt`, then `scripts/check.sh`. Commit
      `test(jetty-vt): a state-writer pin can excuse a field a later build carries` (`Refs #620`).

## Task 3: vt-diff's case-format tests split (pure move)

- **Files:** `tools/vt-diff/src/spec/tests.rs` (662 lines) → keep the file-level and expectation tests; move the
  step and query tests to `spec/tests/steps.rs`: `EVERY_STEP` through `parses_every_step_kind`, then
  `a_step_with_two_actions_is_an_error` through `undefined_or_duplicate_marks_are_errors`, and
  `a_query_step_alone_satisfies_expect`. Shared helpers (`doc`, `parse_one`, `err_message`) become `pub(super)`.
  If `tests.rs` is still over 400 lines (`wc -l`), also move `bad_names_are_errors` to `spec/tests/names.rs`.
- **Requirement:** names and assertions unchanged; only `mod`/`use` lines change.
  `cargo test -p vt-diff --lib spec::` counts the same before and after.
- [ ] Move, count, `scripts/check.sh`. Commit `refactor(vt-diff): the case-format tests load from their own files`
      (`Refs #619`).

## Task 4: A search case can start at the edge or past a row's last cell (vt-diff, #619)

- **Files:** `tools/vt-diff/src/spec/query.rs` (`Query::Search` `:34`, `RawSearch` `:93`, the search arm of
  `parse` `:166`; re-export in `spec/mod.rs`); `engine/jetty/query.rs` (the search loop `:48-75`); the tests in
  `engine/jetty.rs` (`:207`); `spec/tests/steps.rs`; `tools/vt-diff/corpus/06-search.toml`; `corpus/uncovered.txt`
  (regenerated if it changes).
- **Interfaces:**
  - `pub enum SearchStart { At(At), Past(i64), Edge }`, and `Query::Search { from: SearchStart, .. }`.
  - Parsing a search's `from`: an array or a string → `At` through `at()`. `{ edge = true }` → `Edge`.
    `{ past = <row> }` → `Past(row)`. Any other table, `edge = false`, or both keys is an error naming the four
    forms. `text`, `span`, `prompt` and `command_output` keep `at()`, so a table is an error there.
  - The jetty adapter:
    - `Edge` → `SearchFrom::Edge(term.screen_kind())`.
    - `Past(row)`: take the position of `(row, cols - 1)`, then `Position::new(screen, line, offset + 1)` with
      `checked_add`. If `term.locate` puts that position on another row (the row wraps), the start cannot be
      resolved (`None`).
    - Resumes stay `SearchFrom::At`.
- **Tests:**
  - `steps.rs`: `a_search_starts_at_the_edge_or_past_a_row`: both forms parse.
    - Adversarial errors: `{ edge = false }`, `{ edge = 1 }`, `{ past = 0, edge = true }`, `{ near = 0 }`, and a
      text step with `from = { edge = true }`.
    - A mark named `edge`, used as `from = "edge"`, is still `At::Mark`.
  - `engine/jetty.rs`: `past_a_wrapped_row_is_not_a_start`. `JettyVt::new(5, 2, 10)` fed `abcdefg` (row 0 wraps):
    `{ past = 0 }` answers `None`. The same start on an unwrapped row, searching backward, finds the row's last cell.
  - Corpus, `06-search.toml`, each `covers = ["Regex search over scrollback"]`, `principle = 4`. The sources quote
    the `jetty-vt.md` Rulings sentence (`:454-456`) and the jetty-vt design's 5.4 Search line the file already
    quotes. Expected values as `crates/jetty-vt/tests/search/edges.rs` asserts them:
    - `search_backward_from_past_a_rows_last_cell_finds_that_cell`: `[10, 2]`, `'abcdefghix'`.
      `{ past = 0 }`, backward, `x` → `[[0, 9], [0, 9]]`. Then from `[0, 9]` backward → `"none"`.
    - `search_forward_from_past_a_wide_char_at_a_rows_end_starts_on_the_next_line`: `[10, 2]`,
      `'abcdefgh中\r\n中'`. `{ past = 0 }`, `中` → `[[1, 0], [1, 1]]`.
    - `search_forward_from_the_edge_finds_the_oldest_cell`: `[5, 2]`, `scrollback = 3`,
      `'q\r\nxa\r\nb\r\nxc\r\nd\r\ne'`, `x` → `[[-3, 0], [-3, 0]]`.
    - `search_backward_from_the_edge_finds_the_newest_cell`: `[5, 2]`, `'ab\r\ncdefx'`, `x` → `[[1, 4], [1, 4]]`.
    - `search_from_the_edge_on_a_one_column_screen`: `[1, 2]`, `scrollback = 3`, `'q\r\nx\r\na\r\nb\r\nc\r\nd'`,
      `x` → `[[-3, 0], [-3, 0]]`.
  - Break: the adapter maps `Edge` to `At(the oldest position)`. `cargo test -p vt-diff --test conformance` fails
    naming the oldest-cell cases.
- [ ] Red, implement, show the break, `cargo run -p vt-diff -- uncovered` (commit any change), `scripts/check.sh`.
      Commit `test(vt-diff): corpus cases for a search from the edge and from past a row's last cell`
      (`Refs #619`).

## Task 5: The #621 ruling, recorded (vt-diff corpus, vt-reference)

- **Files:** `tools/vt-diff/corpus/04-altscreen.toml` (after `alt_flags_follow_the_active_screen`, `:153`);
  `tools/vt-reference/known-failures.toml` (beside the existing mode-47 entries, `:26-39`, in the file's order).
- **Cases:**
  - `su_after_leaving_the_alternate_with_47_scrolls_the_primary_into_scrollback`.
    - `[5, 3]`, `'a\r\nb\e[?1049hX\e[?47l\e[S'`; `covers` the inventory keys DECSET 47 and CSI Ps S, spelled as
      `alt_47_sets_every_alternate_flag` and `su_scrolls_into_scrollback` spell them; `principle = 1`.
    - Expect `screen = ["b", "", ""]`, `scrollback = ["a"]`.
    - Sources: one quote each.
      - xterm-snapshots fe8ad11 `dpmodes` `srm_ALTBUF` and `xtermScroll`'s `scroll_all_lines`, quoted as
        `04-altscreen.toml` and `04-scrollback.toml` already quote them.
      - Ghostty c390e717 `src/terminal/Terminal.zig`, `switchScreenMode` (`const to ... = if (enabled) .alternate
        else .primary`) and `scrollUp`.
      - kitty 87dddf22 `kitty/screen.c`, `screen_scroll`'s `add_to_history` line.
  - `su_after_47_in_a_region_set_on_the_alternate_keeps_scrollback_empty`.
    - `[5, 3]`, `'a\r\nb\r\nc\e[?1049h\e[1;2r\e[?47l\e[S'`; `covers` DECSET 47 and Scroll region into scrollback;
      `principle = 3`.
    - Expect `screen = ["b", "", "c"]`, `scrollback = []`. The margins carry back (`alt_1047_exit_carries_the_scroll_region_back`),
      and a region with a bottom margin feeds no history (decision 9).
    - Sources: the `ptyx.h` margins quote and the decision 9 quote, as in those files.
  - Known failures: `rio` and `alacritty`, each for both cases. Reason: "ignores mode 47: it stays on the alternate
    screen, which keeps no scrollback, so SU leaves the primary as it was".
- [ ] Red: run `cargo test -p vt-diff --test conformance` with one expectation altered (`scrollback = []` in the
      first case); it fails naming the case. Revert it; it passes. Run
      `cargo test --locked --manifest-path tools/vt-reference/Cargo.toml --test conformance` before adding the
      known failures; it names the four unlisted failures. Add them, then run `scripts/check-vt-reference.sh` and
      `scripts/check.sh`, recording both counts.
- [ ] Commits: `test(vt-diff): SU after leaving the alternate screen with 47 pushes into the primary's history`
      (`Refs #621`); `test(vt-reference): rio and alacritty ignore mode 47 in the SU cases` (`Refs #621`).

## Task 6: Close the plan

- [ ] **Follow-ups.** Before landing, do the closely related follow-ups that need no owner decision and take about
      half a day or less: review findings in the files this plan changed, and the remaining items of #617, #619,
      #620 and #621. Land them with this work. File as an issue, and recommend:
      - vt-reference's fuzz reports streams that switch with `?47`, `?1047` or `?1048` as leads, though the
        references ignore those modes (`tools/vt-diff/src/corpus.rs:422` emits `?47h`/`?47l`). This needs a design
        for the report's classes (ADR-0059), so file it; do not build it.
      - Anything else that needs an owner ruling, a hand check, another wave-2 plan's files, or a new design.
- [ ] **Owner review.** `jetty-vt.md` § Scope and ruling principles: "each change that adds rulings lists them for
      the owner's review before it lands". Bring the owner, once, the #621 decision row above and one line per new
      corpus case (seven). If the owner rules against the #621 recommendation, drop Task 5's commits, record the
      ruling in the ledger, and comment it on #621.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then
      `git log --oneline <old-base>..main -- crates/jetty-server/src/query.rs crates/jetty-server/src/query
      crates/jetty-vt/src/state_vt tools/vt-diff tools/vt-reference docs/engineering/jetty-vt.md`. Re-read each change
      against this plan's code.
- [ ] **Gate:** rebuild; `scripts/check.sh` with every count, `scripts/check-vt-reference.sh`, and the untouched
      check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, each ruling, and the issues filed.
      Commit `docs(plans): the vt search and pin plan's ledger of rulings` (`Refs #617`).
- [ ] **Land:** `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`.
- [ ] **Issues**, each with the landed sha: `gh issue close N --comment "Landed in <sha>: <one line>"` for #617,
      #619, #620, and #621 (the ruling, the two case names, and the reference gap). If anything is left, comment on
      the issue instead, naming what landed and what is left.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md` § Retiring, walking it section by section.
      What shipped lives in `query.rs`'s module doc, `pinned.rs`'s `PINNED` doc, `jetty-vt.md:531-533`, the corpus
      and `known-failures.toml`. Every open item goes to an issue. Run `git grep -n 2026-12-14-vt-search-pin` and
      de-link each hit. Delete the file, naming the sha that holds its last version, and land it with
      `scripts/land.sh`.
- [ ] **Clean up:** remove the worktree and the `plan/vt-search-pin` branch. Report the ledger, the counts and the
      issues filed.

## Ledger of rulings

Executed 2026-12-14 on `plan/vt-search-pin` from base 8bd794d2 (main did not move; the rebase was a no-op).

**Task 0.** `check.sh` at the base: cargo tests Passed: 6350, Failed: 0; the script tests' files each Failed: 0
(`run-all.test.sh` Passed: 19, Failed: 0); cargo deny ok. `git log f40bc55b..main` over the plan's paths printed
nothing. Every cited line held except `jetty-vt.md`'s exception sentence, at `:529-532`.

**Gate at the head (e225f8ce).** `check.sh` exit 0: cargo tests Passed: 6368, Failed: 0; `run-all.test.sh`
Passed: 19, Failed: 0; cargo deny ok. `check-vt-reference.sh` exit 0: Passed: 35, Failed: 0. The untouched check
printed nothing.

**Rulings** (deviation or decision, reason, cost if wrong):

- The owner approved the decisions table on 2026-12-14, #621 included, so Task 6's owner review did not stop the
  session; the seven new cases are listed in the session's report. Cost if wrong: none; the approval is the owner's.
- `jetty-vt.md`: the edit replaced the exception sentence at `:529-532` (the plan said `:531-533`). It is the same
  sentence, so nothing is lost.
- Task 4 also ran `cargo check --locked --manifest-path tools/vt-reference/Cargo.toml --all-targets`, because the
  task changed the vt-diff API that the tool builds against. Cost: a minute.
- Task 5 also ran `cargo run -p vt-diff -- uncovered` (unchanged). Cost: none.
- Task 2's `cursor_style` test feeds `\x1b[2 q`, not `\x1b[5 q`. A blinking style also changes `modes`, which the walk
  visits first, so the test would not reach `cursor_style`. Cost: none; the test still checks the `cursor` prefix.
- Task 2: one walk (`Walk` in `observe/asserts.rs`) serves both the excusing check and the plain one, so the old
  `first_difference` is not duplicated.
- Task 3 was reviewed by a sorted-line diff of the old file against the three new ones. Only `mod`/`use` lines,
  `pub(super)` on three helpers and two `//!` headers differ. `spec/tests.rs` was still 448 lines after the first move,
  so `bad_names_are_errors` went to `spec/tests/names.rs`, as the plan allowed.
- Final review fixes, in the plan's files with no owner decision:
  - Two resume tests (`a_resume_point_evicted_on_a_screen_left_answers_gone`,
    `a_forward_search_never_restarts_on_the_other_screen`) pin Review Focus 2's eviction-plus-switch combination.
  - The search's work moved to `query/search.rs` as `Searching { .., resume: Option<Pos>, restarts }`. `query.rs`
    went from 439 to 395 lines (standards §1.3), and a resumed search can now only hold a position.
  - A test covers the excuse rule's `[` boundary (`primary.rows`).
  - The second #621 case quotes `xtermScroll`, as its sibling in `04-scrollback.toml` does.
- Parked and not fixed (the final reviewer triaged each as fine to keep; cost: cosmetic only):
  - `a_match_in_the_oldest_row_after_the_eviction_is_found` floods one row at a time (about 1.3 s for the module).
  - Docs on test-only items.
  - Mixed import style in `pinned.rs`.
  - The `Past` doc's out-of-range case.
  - The wide-char `past` case is pinned only by the corpus. The adapter's `+1` is pinned elsewhere: by the backward
    corpus case and by `past_a_wrapped_row_is_not_a_start`.
- The evicted-plus-left test overlaps the screen-left test. jetty-vt's `locate_past` maps a position on the inactive
  screen to stale, as `active_point_past`'s screen check does, so no single reorder separates them. It stays as the
  explicit pin of the combination.

**Issues filed:**
- #625: vt-reference fuzz reports mode 47, 1047 and 1048 streams as leads (needs a design, ADR-0059).
- #626: `SearchOutcome::Gone`'s protocol doc names one cause of several (`jetty-protocol` belongs to another wave-2
  plan).
