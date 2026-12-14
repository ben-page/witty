# VT Handoff and Engine Test Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The state writer stops writing history rows the receiver drops (#397), and its output is pinned so a newer
build must still restore it (#385). Scrollback search finds matches at both edges of the text (#160). jetty-vt's and
vt-diff's test checks tighten (#401, #117), three oversized jetty-vt test files split (#402), and two plan-local ids
leave the code (#446, #488).

**Architecture:**
- `state_vt::write` writes only a history's newest `cap()` rows. A checked-in pin of the writer's bytes is restored by
  every later build and compared with that build's reading of the same input.
- Search takes `SearchFrom::{At(position), Edge(screen)}`, in jetty-vt and on the wire. The driver's `from` gets a
  side (before, at, after its cell): `Edge` is before the oldest cell going forward and after the newest going
  backward, and an offset past its row's last cell is after that cell. The bar wraps from `Edge`.
- The jetty-vt random test and vt-diff's fuzz check, after every step that is not a resize, that history grew past
  neither its cap nor its length before the step. vt-diff's `Snap::diff` reports a history-only difference as its
  own kind, and vt-reference classifies jetty-vt holding more of it as intended.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency. jetty-protocol `PROTO_VERSION` goes up by one.

**Spec:** the issues.
- #397: a round trip keeps only the newest `cap` rows of a history a reflow left over its cap. Decide whether to keep
  the excess, and until then "have the writer skip the oldest `len - cap` rows, since the receiver drops them anyway".
- #385: the writer relies on `OSC 133;P` marking without a fresh line, `?47` switching without clearing, `?1048h`
  saving like DECSC, `ESC [ 0 ?` reaching the CSI ignore state, and an OSC cut by one byte past its cap. "Check in a
  fixture of bytes written by one build (with the projection it must restore to), and a test that every later build
  restores it", plus a line in `docs/engineering/jetty-vt.md` that changing how the engine parses these sequences is
  a handoff compatibility change.
- #160: four misses: a one-cell match in the last cell of the start row; a backward wrap while scrolled back misses
  lines newer than the last live update; a forward search from the edge cannot find a match at the oldest line's
  first cell; on a 1- or 2-column terminal a match at the oldest line's first cell is missed. "A past-the-end and a
  before-the-start position in the engine would remove all four."
- #401:
  - `check_invariants` should assert a cell's extras bit is set exactly when `zero_width(col)` is non-empty.
  - The random test and the vt-diff fuzz should bound history per step, not at 4 times the cap.
  - `Snap::diff`'s `size: history …` after a narrowing is an intended difference.
- #117 (live items only, see Already done): `|:--` separator rows; `\\|`; no short-row test; duplicate `attrs`
  names; `load_dir`'s test leaks its temp dir; no test of an expected cell outside the screen; `vt-diff conformance`
  exits 0 when cases fail; `known-failures.toml` spelled twice; the `toml` parameter shadows the crate; no test of an
  unknown field in `not-engine.toml`.
- #402: split `grid/reflow/tests.rs` (768 lines) and `grid/history/tests.rs` (492). The render file is not this
  plan's.
- #446: `grid/history/tests.rs:335` cites "Review Focus 2". #488: `payloads_are_the_five_plan_b_payloads`
  (`tools/vt-diff/src/measure.rs:410`).

**Binding:** `docs/engineering/standards.md` §1.3 (the ~400-line review), §1.4, §2; `docs/rules/process/specs-and-plans.md`.

## Owner decisions taken by this plan

None is left for the owner. One to know: Task 6 changes the window protocol (`PROTO_VERSION` + 1).

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #397: over-cap rows in a handoff | Written, then dropped by the receiver: up to 3 caps of bytes for nothing. | The writer skips the oldest `len - cap` rows, as the owner directed for this batch. Main never keeps such rows past a narrowing, so the handoff loses nothing main would keep. | A reader allowance: the target would need a restore-only cap override in `Config` or `History`, a new handoff contract for an S-sized gain. |
| #385: what "the projection it must restore to" is | No pin. | A pin is the writer's bytes, escaped text, one file per writing build (`crates/jetty-vt/testdata/state-vt/<date>.txt`). Each pin, fed to a fresh terminal, must observe what this build observes for the same input (`observe`), and must still contain the four sequences it pins. The newest pin must equal what this build writes, so a writer change adds a pin and keeps the old ones. The OSC cut is pinned by asserting `MAX_OSC_BYTES == 1 << 20`, because its fixture would be 1 MiB. | A `Debug` dump of `Observed` as the oracle: thousands of lines, and it breaks on every projection change. `insta`: a new dev-dependency for jetty-vt. Raw bytes: unreadable in review. |
| #160: how a search names the edges | `from: Pos`, exclusive. No value lies before line 0 offset 0, so no `Pos` can mean "before the start". | `SearchFrom::{At, Edge(screen)}` in jetty-vt and on the wire (protocol bump). An `At` offset past its row's last cell is after that cell. `Edge` carries the screen, so a wrap sent for the primary never searches the alternate. | Sentinel `Pos` values overload real positions and cannot express "before the start". Or keep the four misses. |
| #160: when the bar wraps | Once from `edges.newest` (the last live update) or `edges.oldest`, unless the search started at that edge. | Once from `Edge`, after any search that started `At` a position. `SearchEdges` keeps only `start`; `TermView::live_bottom` goes if nothing else reads it. | One extra search when nothing matches anywhere (a round trip, no visible change). |
| #401: the per-step history bound | `len <= 4 × cap` always. | After any step that is not a resize, `len <= max(cap, len before the step)`. A push evicts at or over the cap, so this holds exactly and needs no state beyond the last length. It is tighter than the issue's "since the last resize". | The issue's form: weaker, and it needs the length kept from the last resize. |
| #401: classifying the history difference | `size: history …`, a lead. | `Snap::diff` writes `history: …` when only the history lengths differ; vt-reference puts a case whose only jetty-vt lines are `history:` lines where jetty-vt holds more in a new class, `Intended`, which the report lists and counts. | Dropping those lines would hide them; keeping them buries real leads. |
| #117: exit status | `vt-diff conformance` exits 0. | It exits non-zero on exactly the problems the gate test reports. Both call one new function. | Two rules that drift. |
| #117: coverage granularity | Open. | Left open. It needs per-sequence `covers` in the corpus, and the docs batch (#322, #497) rewrites `tools/vt-diff/corpus` next. | A corpus conflict with that batch. |
| Test files split first | `state_vt/tests.rs` is 1152 lines; jetty-ui `search.rs`'s inline tests are about 500. | Both split before Tasks 3, 4 and 6 add to them, beside #402's two files. | Adding to oversized files. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh vt-handoff` (`~/Solutions/jetty-vt-handoff`, branch
  `plan/vt-handoff`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit; report counts ("Passed: N, Failed: 0"). Show every
  new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate. Stage by path. Each commit carries `Refs #N` for its issues.
- Moved tests keep their names and assertions; only `use` lines and `mod` declarations change.
- No `unwrap`/`expect` outside tests, no sleep in a test, nothing new on the feed or render path.
- Shared files, edited only as stated:
  - `crates/jetty-protocol/src/lib.rs`: `PROTO_VERSION` + 1 and one appended doc line.
  - `docs/engineering/jetty-vt.md`: in § The state writer, the not-carried bullet "History rows a reflow kept over the
    cap" is edited in place and the sentence "They round trip within one build only: … (#385)." is replaced by the
    #385 line; in § Queries and shell marks, "Rulings", the clause "and exclude `from`" gains its exception in place.
    No other line. The docs batch (#497) splits this file next: keep it to these three spots.
- **Untouched** (other wave-1 plans and in-flight branches). At every task this prints nothing:
  `git diff main...HEAD -- scripts crates/jetty-config crates/jetty-core crates/jetty-context crates/jetty-render
  crates/jetty-tray crates/jetty-dbus crates/jetty-platform apps crates/jetty-vt/src/event.rs
  crates/jetty-vt/src/ops/reset.rs crates/jetty-term/src/events.rs crates/jetty-term/src/batch.rs
  crates/jetty-term/src/notify.rs crates/jetty-server/src/run.rs crates/jetty-server/src/router
  crates/jetty-server/src/layout_saver.rs crates/jetty-server/src/damage crates/jetty-server/src/helper.rs
  crates/jetty-ui/src/app/pointer* crates/jetty-ui/src/pointer* crates/jetty-ui/src/select_mode*
  crates/jetty-ui/src/app/select_mode* crates/jetty-ui/src/app/drags.rs crates/jetty-ui/src/menus
  crates/jetty-ui/src/shortcuts.rs crates/jetty-ui/src/input_router.rs crates/jetty-ui/src/tabs* crates/jetty-ui/src/chrome*
  crates/jetty-ui/src/app/settings_dialog* crates/jetty-ui/src/settings_dialog* crates/jetty-ui/src/overview
  crates/*/benches tools/vt-diff/corpus tools/vt-reference/verdicts.toml docs/user docs/adr docs/superpowers/specs
  docs/engineering/standards.md`.
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings" and report it.
- The closing task (Task 10): rebase, gate, land, close or comment on each issue, retire this plan, and remove the
  worktree and branch.

## Review Focus

1. **A handoff of a history a narrowing left over its cap.** The row at the cut may be a continuation, start with a
   wide character after a leading spacer, or follow a dropped row that held the only mark with another folder. The
   target must observe the source's newest `cap` rows exactly. Task 3's adversarial cases pin this.
2. **An engine change that alters how an older pin restores.** The pin test fails naming the first differing field,
   and its message says this is a handoff compatibility change. Task 4.
3. **A wrap while the screen switched.** `Edge(Primary)` with the alternate screen active answers `OtherScreen`
   (`Gone` on the wire): the bar says "No matches" and never jumps to the other screen. Tasks 5 and 6.
4. **Narrow terminals and wide characters at the edges.** 1- and 2-column screens, and a wide character in the last
   two columns under an "after" `from`. Task 5.
5. **A chunked search from the edge.** It resumes through `More` without searching the first line twice or skipping
   it. Tasks 5 and 6.

## Already done (close or trim at landing)

- #117 masking: a jetty-vt known failure must list its `mismatches` (`tools/vt-diff/corpus/known-failures.toml:1-10`,
  `KnownFailure::mismatches` in `conformance/ratchet.rs`).
- #117 `main.rs` doc columns: aligned (`tools/vt-diff/src/main.rs:1-12`). `USAGE` is 85 characters, within rustfmt's
  100 (`src/lib.rs:65-66`). Task 0 re-reads both and drops them if still so.
- #488's "D10 says" string: fixed in 6da5ac90 (`git grep -n "D10 says" -- crates tools` prints nothing).

## File structure

| File | Change |
|---|---|
| `crates/jetty-vt/src/grid/{reflow,history}/tests.rs` → `+ tests/*.rs` | Split (Task 1) |
| `crates/jetty-vt/src/state_vt/tests.rs` → `+ tests/*.rs` | Split (Task 1); `tests/pinned.rs` new (Task 4) |
| `crates/jetty-vt/src/grid/testing.rs`, `terminal/random.rs` | #401 checks (Task 2) |
| `crates/jetty-vt/src/state_vt/mod.rs` | Skip over-cap rows (Task 3) |
| `crates/jetty-vt/testdata/state-vt/<date>.txt` | The first pin (Task 4) |
| `crates/jetty-vt/src/query/search{.rs,/driver.rs}`, `grid/position.rs`, `state/screens.rs`, `terminal.rs`, `lib.rs` | `SearchFrom`, sides (Task 5) |
| `crates/jetty-term/src/{query.rs,wire.rs,tests/query.rs}`, `tools/vt-diff/src/engine/jetty/query.rs` | Callers (Tasks 5, 6) |
| `crates/jetty-protocol/src/{search.rs,lib.rs}`, `tests/{golden,roundtrip,external_construction}.rs` | Wire `SearchFrom` (Task 6) |
| `crates/jetty-server/src/query.rs` | `from: SearchFrom` (Task 6) |
| `crates/jetty-ui/src/search.rs` → `search/tests.rs`, `search/matches.rs`, `app/search.rs`, `term_view.rs` (+ tests) | The bar's wrap (Task 6) |
| `tools/vt-diff/src/{fuzz.rs,engine/mod.rs,measure.rs}`, `tests/fuzz.rs` | Task 7 |
| `tools/vt-diff/src/{inventory.rs,spec/*,conformance/*,main.rs,lib.rs}`, `tests/conformance.rs` | Task 8 |
| `tools/vt-reference/src/differential{.rs,/tests.rs}` | Task 9 |

---

## Task 0: Pre-flight

- [ ] Create the worktree and run `scripts/check.sh`. Stop if it is not green, and record its counts in the ledger.
- [ ] `git log --oneline aba7ddb1..main -- crates/jetty-vt tools/vt-diff tools/vt-reference crates/jetty-protocol/src/search.rs crates/jetty-term/src/query.rs crates/jetty-server/src/query.rs crates/jetty-ui/src/search*`.
      Read each commit's diff, and record a ruling for any task it moves.
- [ ] Re-check each claim the tasks rely on, and record the results:
  - `wc -l` of the five test files to split;
  - `git grep -n -i 'review focus' -- crates/jetty-vt`;
  - `git grep -n 'plan_b_payloads'`;
  - the lines cited in Spec and Already done;
  - `grep -n 'PROTO_VERSION: u32' crates/jetty-protocol/src/lib.rs`;
  - whether jetty-vt resizes on any fed sequence (`git grep -n 'fn resize' crates/jetty-vt/src/ops crates/jetty-vt/src/dispatch`). If one does, Task 2's per-step bound exempts it, and the ledger says so.

## Task 1: Split the oversized jetty-vt test files (#402, #446)

- **Files:** `crates/jetty-vt/src/grid/reflow/tests.rs`, `grid/history/tests.rs`, `state_vt/tests.rs`, and new
  `tests/` directories beside each, in the `tests.rs` + `tests/<part>.rs` layout of
  `crates/jetty-tray/src/service/tests/`.
- **Requirement:** pure moves. Each `tests.rs` keeps the shared helpers and declares its parts. No file may end over
  ~400 lines. Suggested cuts, by the functions each part holds:
  - reflow: `rows.rs` (the `rows_*` and `truncate_*` tests); `cols.rs` (`shrink_rewraps_a_long_line` through
    `history_is_reflowed`, plus `positions_survive_reflow` through `reflow_of_a_megabyte_line_keeps_the_held_tail`);
    `cap.rs` (`full_history` through `widening_back_gives_back_the_excess_slots`); `cases.rs` (`Case`, `CASES` and
    the two tests after them).
  - history: `tests.rs` keeps the ring tests through `start_live_at_rejects_a_history_that_holds_rows`;
    `positions.rs` takes `long_line` to the end.
  - state_vt: `rows.rs` (cells, text, tab starts, `history_rows_round_trip`); `shared.rs` (links through the
    pending wraps on leading spacers); `alternate.rs`; `parser.rs` (`assert_finishes_the_same` to
    `an_osc_cut_at_the_cap_finishes_the_same`); `history_cap.rs`
    (`a_history_over_its_cap_round_trips_as_its_newest_cap_rows`). Helpers used by two parts (`small`, `fed`,
    `terminal`, `twelve_lines`) stay in `tests.rs` as `pub(super)`.
- [ ] Before each move, record that file's test count: `cargo test -p jetty-vt --lib grid::reflow`, then
      `grid::history`, then `state_vt`. After the move, each count is unchanged.
- [ ] In the moved `offsets_survive_evicting_part_of_a_line`, delete "Review Focus 2: " and keep the rule the
      comment states (#446). `git grep -n -i 'review focus' -- crates/jetty-vt` prints nothing.
- [ ] Untouched check, `scripts/check.sh`. Commit one per file:
      `refactor(jetty-vt): the reflow tests split by what they resize` (Refs #402),
      `refactor(jetty-vt): the history tests split; a comment states its rule, not a plan item` (Refs #402, #446),
      `refactor(jetty-vt): the state writer's round-trip tests split by what they carry` (Refs #397, #385).

## Task 2: jetty-vt's invariant and history-bound checks (#401)

- **Files:** `crates/jetty-vt/src/grid/testing.rs`, `crates/jetty-vt/src/terminal/random.rs`.
- **Requirements:**
  - `check_pairs` (or a sibling that `check_invariants_of` calls for every held and live row) panics with
    `"{which}: cell {col} has the extras bit {bit} but zero-width text {text:?}"` unless
    `cell.has_extras() == !row.zero_width(col).is_empty()`.
  - `run` (`random.rs:47`) keeps the primary history's length before each step. After any `Step::Feed` or
    `Step::ScrollViewport`, inside the `catch_unwind` so a failure names the seed, it asserts
    `len <= max(SCROLLBACK, len_before)`. The message names both numbers. A `Step::Resize` is exempt.
- **Tests (in `testing.rs`'s `mod tests`, beside `check_invariants_rejects_a_wide_cell_without_a_spacer`, whose
  `grid(…)` builder they reuse):**
  - `check_invariants_rejects_an_extras_bit_without_zero_width_text`: `#[should_panic(expected = "has the extras
    bit")]`. State: `grid(4, 1, 0, &["ab"])`, then `rows[0].cells_mut()[1] = cells[1].with_extras(true)`.
  - `check_invariants_rejects_zero_width_text_without_its_extras_bit`: the same expectation. State: `grid(4, 1, 0,
    &["a\u{301}b"])` (the notation attaches the mark to column 0), then clear column 0's bit through `cells_mut()`.
  - Adversarial: the existing `row_notation_builds_wide_cells_marks_and_spacers` row, with a mark on a wide cell,
    passes `check_invariants` unchanged.
  - The random check is shown failing once: break `History::evict_if_full` to evict only at `2 * cap`. Then
    `random_feeds_and_resizes_keep_the_invariants` panics naming a seed. The old `4 × cap` assert in
    `check_invariants_of` alone does not catch it: run with the new assert commented out to show it passing. Revert.
- [ ] Write the two tests; run `cargo test -p jetty-vt --lib grid::testing`: both fail (no panic).
- [ ] Implement both checks; run `cargo test -p jetty-vt`. A failure in any existing test is a real finding: stop,
      investigate, and record a ruling. Never loosen the check to pass.
- [ ] Show the random check failing as above, then revert. Untouched check, `scripts/check.sh`. Commit:
      `test(jetty-vt): invariants check the extras bit; history never grows past its cap between resizes` (Refs #401).

## Task 3: The state writer skips rows the receiver drops (#397)

- **Files:** `crates/jetty-vt/src/state_vt/mod.rs` (`write`, `write_alternate`; both chain
  `grid.history().iter()`, at `:39` and `:72`), `state_vt/tests/history_cap.rs`, `docs/engineering/jetty-vt.md`.
- **Interface:** `fn held_rows(grid: &Grid) -> impl Iterator<Item = &Row>`, private in `state_vt/mod.rs`. It yields
  the newest `history.cap()` history rows, then the grid's rows. Both call sites use it. Update `write`'s doc to say
  why: the receiver, held to the same cap, would drop the rest.
- **Tests (in `state_vt/tests/history_cap.rs`):**
  - `a_history_over_its_cap_round_trips_as_its_newest_cap_rows` keeps its name and assertions, and adds: the bytes
    are a fixed point, `target.state_as_vt() == written` (the pattern of jetty-term's
    `from_vt_recreates_the_state_as_vt_output`). Today it fails: the source writes 16 rows, the target 6.
  - `the_rows_at_the_cut_round_trip`. State: `small()`, input built like the test above, then a narrowing resize.
    Use `assert_terminal_round_trips_to_cap` (`observe.rs:290`) for the projection, plus the fixed point. Cases:
    - the oldest kept row continues a line whose first row is dropped;
    - the oldest kept row starts with a wide character after the dropped row's leading spacer (narrow to an odd width);
    - the only shell mark with another `OSC 7` folder is on a dropped row, and a kept row has a mark with the
      terminal's current folder;
    - a history at exactly its cap, and one under it, lose nothing: `assert_terminal_round_trips` (every row
      compared) and the fixed point both hold.
- [ ] Write the tests; run `cargo test -p jetty-vt --lib state_vt`: the fixed points fail.
- [ ] Implement. Run `cargo test -p jetty-vt` (the random round trip included): all pass.
- [ ] `docs/engineering/jetty-vt.md`, § The state writer, the not-carried bullet "History rows a reflow kept over
      the cap …", edited in place: the writer writes only the newest `cap` rows, all that a receiver held to its cap
      keeps.
- [ ] Untouched check, `scripts/check.sh`. Commit:
      `fix(jetty-vt): the state writer skips history rows the receiver would drop` (Refs #397). The body records the
      decision: the writer skips the rows rather than the reader keeping them, and why.

## Task 4: Pin the state writer's output (#385)

- **Files:** new `crates/jetty-vt/src/state_vt/tests/pinned.rs` and `crates/jetty-vt/testdata/state-vt/<YYYY-MM-DD>.txt`
  (the day it is written); `docs/engineering/jetty-vt.md`.
- **The pinned case**, a `const` in `pinned.rs` with a comment that it never changes (a new case gets a new name and
  its own pins):
  - Config: `Config::new(Size::new(10, 4))` with `scrollback = 6` (`small()`).
  - `HEAD`: twelve numbered lines (a full history); SGR colors and an OSC 8 link; a wide character wrapping into a
    leading spacer; a tab start; a shell prompt `OSC 133;A`, `B`, `C` and `D;1`, with an `OSC 7` folder; text on the
    alternate screen entered and left with `?1049h` / `?1049l`; `?1048h`; a title and a pushed title; then `ESC [ 1 ?`,
    which leaves the parser in the CSI ignore state. Reuse the inputs of `marks_exit_status_and_cwd_stamps_round_trip`,
    `an_inactive_alternate_screen_round_trips` and `every_parser_state_finishes_the_same`.
  - `REST`: `5mX`.
- **Pin format:** the file holds `<[u8]>::escape_ascii` text of the written bytes. Raw newlines are ignored, so the
  file may be wrapped anywhere. `PINNED: &[(&str, &str)]` lists `(date, include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
  "/testdata/state-vt/<date>.txt")))`, oldest first. `fn unescape(text: &str) -> Vec<u8>` reverses `escape_ascii`
  (`\t \r \n \\ \' \" \xHH`). It is a test helper and may panic on malformed text.
- **Tests (in `pinned.rs`):**
  - `unescape_inverts_escape_ascii`: all 256 byte values, escaped then unescaped, with a raw newline inserted after
    every 7th character of the text. Adversarial: `\\x41` (an escaped backslash, then `x41`) unescapes to `\x41`.
  - `every_pin_restores_as_this_build_reads_its_input`, for each pin:
    - `source` = a fresh terminal fed `HEAD`; `target` = a fresh terminal fed `unescape(pin)`;
      `assert_observe_the_same`;
    - then `REST` fed to both, and the assert again (the ignore state finishes the same);
    - the pin holds `ESC ]133;P`, `ESC [?47h`, `ESC [?1048h` and `ESC [0?`, which shows the pin exercises what #385
      lists;
    - the failure message adds: "an older build's handoff no longer restores: changing how the engine parses a
      sequence the state writer writes is a handoff compatibility change (docs/engineering/jetty-vt.md § The state
      writer)".
  - `the_newest_pin_is_what_this_build_writes`: `state_as_vt` of `source` equals the last pin. On failure it says
    to add a pin named for today holding the escaped bytes it prints, and to keep the older pins.
  - `the_osc_cap_is_pinned`: `assert_eq!(crate::parser::MAX_OSC_BYTES, 1 << 20, …)`. The message says that an older
    build cut its OSC at its own cap, plus one byte, so a different cap restores the cut differently.
- [ ] Write `unescape` and its test, with an empty `PINNED`. Show the test failing once with the `\x` arm dropped,
      then passing. Write the other three tests and run:
      `the_newest_pin_is_what_this_build_writes` fails, printing the bytes. Write them into the pin file (wrap after each
      `\r\n` escape) and add the entry. All four pass.
- [ ] Show `every_pin_restores…` failing once: temporarily make `OSC 133;P` start a fresh line as `A` does
      (`ops/marks.rs`). Revert. Show `the_newest_pin…` failing once by adding a byte to the pin, then revert.
- [ ] `docs/engineering/jetty-vt.md`, § The state writer: replace "They round trip within one build only: a newer
      build restoring an older build's bytes is not yet pinned (#385)." with one sentence. It says that each writing
      build's bytes for a fixed input are pinned in `crates/jetty-vt/testdata/state-vt/` and restored by every later
      build (`every_pin_restores_as_this_build_reads_its_input`), and that changing how the engine parses a sequence
      the writer writes, or `MAX_OSC_BYTES`, is a handoff compatibility change.
- [ ] Untouched check, `scripts/check.sh`. Commit: `test(jetty-vt): a pinned state from this build must restore in
      every later one` (Refs #385).

## Task 5: Search from an edge, and from past a cell (#160, engine)

- **Files:** `crates/jetty-vt/src/query/search.rs`, `query/search/driver.rs` (`search` `:16`, `nothing_beyond`
  `:89`, `find_in` `:128`), `grid/position.rs` (`locate` `:104`), `state/screens.rs` (`locate` `:78`),
  `terminal.rs` (`search` `:290`), `lib.rs` (re-export), `tests/search.rs`, `tests/support/query.rs`. Callers that must
  still compile: `crates/jetty-term/src/query.rs:289` (`SearchFrom::At(from_wire(from))`) and
  `tools/vt-diff/src/engine/jetty/query.rs:68` (`At`).
- **Interfaces:**
  - `pub enum SearchFrom { At(Position), Edge(ScreenKind) }` in `query/search.rs`, re-exported. Doc: `Edge` starts
    before the screen's oldest cell going forward and after its newest going backward.
  - `Terminal::search(&self, search: &Search, from: SearchFrom, direction: Direction, budget: usize)`. Errors: `At`
    stale gives `Stale` as today. `At` or `Edge` on the inactive screen gives `OtherScreen`.
  - `Grid::locate_past(&self, at: LineOffset) -> Option<(Point, bool)>`, with `Screens` forwarding it. The `bool` is
    true when the offset lies past its row's last cell (the column was clamped). `locate` becomes
    `locate_past(..).map(|(p, _)| p)`.
  - In the driver, `from` becomes `(Point, Side)` with `enum Side { Before, At, After }`. Forward includes a match
    starting after `from`, or at it when `Before`. Backward includes one starting before it, or at it when `After`.
    `nothing_beyond` is false for `Before` going forward and for `After` going backward. `More` resumes `At` its
    point, as today.
- **Tests (in `tests/search.rs`, built with `fed`/`terminal_with_scrollback` from `support/common.rs`):**
  - `a_backward_search_from_past_a_rows_last_cell_finds_a_match_in_it`. `fed(10, 2, 0, "abcdefghix")`, pattern
    `x`, from `Position::new(Primary, line, u32::MAX)` → `(0, 9)`. Adversarial: from the exact position of `(0, 9)`
    → `NotFound` (the exclusion stays). And "abcdefgh中" with pattern `中`, from past the row → found at `(0, 8)`.
  - `a_forward_search_from_the_edge_finds_the_oldest_cell`. History filled past its cap (`fed(5, 2, 3, …)` with `x`
    leading the oldest held row) → found at `(-3, 0)`. Adversarial: `At` the oldest cell → the next `x`, not that one.
  - `a_backward_search_from_the_edge_finds_the_newest_cell`: an `x` in the bottom-right cell is found.
  - `narrow_screens_find_the_oldest_cell_from_the_edge`: 1- and 2-column terminals, each with history, an `x` at the
    oldest held cell; `Edge` forward finds it.
  - `a_search_from_the_edge_resumes_without_repeating_or_skipping_a_line`, budget 1: the only match in the first line
    → `Found` on the first call; the only match in the second line → `More`, then `Found` from it; no match → `More`
    steps until `NotFound`, never `Found` twice.
  - `an_edge_on_the_inactive_screen_is_an_error`: after `?1049h`, `Edge(Primary)` → `Err(OtherScreen)`. This is the
    same state `a_stale_from_is_an_error` builds.
- [ ] Write the tests; `cargo test -p jetty-vt --test search` fails to compile (`SearchFrom`).
- [ ] Implement, and update every caller. Run `cargo test -p jetty-vt`, `cargo test -p jetty-term` and
      `cargo test -p vt-diff`: all pass. Show the edge tests failing with `Before` treated as `At`, and the past-cell
      test failing with `After` treated as `At`, then revert.
- [ ] `docs/engineering/jetty-vt.md`, § Queries and shell marks, "Rulings": after "exclude `from`", add in the same
      sentence that a `from` past its row's last cell excludes nothing there, and that `Edge` starts outside the
      text.
- [ ] Untouched check, `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-vt --no-deps`, `scripts/check.sh`. Commit:
      `feat(jetty-vt)!: a search starts from an edge of the text or past a cell` (Refs #160).

## Task 6: The wire and the bar search from the edge (#160)

- **Files:** `crates/jetty-protocol/src/search.rs`, `lib.rs` (`PROTO_VERSION` + 1, one doc line),
  `tests/{golden,roundtrip,external_construction}.rs`; `crates/jetty-term/src/{wire.rs,query.rs,tests/query.rs}`;
  `crates/jetty-server/src/query.rs` (`Work::Searching` `:85`, `:281`, `:343`); `crates/jetty-ui/src/search.rs`, new
  `search/tests.rs`, `search/matches.rs`, `app/search.rs`, `term_view.rs` and `term_view/tests.rs`.
- **Interfaces:**
  - jetty-protocol `pub enum SearchFrom { At(Pos), Edge(ScreenView) }`. `SearchQuery.from: SearchFrom`.
    `SearchQuery::new(pattern, from: Pos)` keeps its signature and sets `At(from)`. The `from` doc states both
    variants and the past-the-cell rule.
  - jetty-term: `wire::search_from(SearchFrom) -> jetty_vt::SearchFrom`. `TermState::search_chunk(&self, search,
    from: SearchFrom, budget)`.
  - jetty-server: `Work::Searching { search, from: SearchFrom }`. `More(at)` sets `SearchFrom::At(at)`.
  - jetty-ui: `PendingSearch.from: SearchFrom`; `SearchEdges { start }` and `SearchEdges::of(row_starts)`. On
    `NotFound` or `Gone` after a search `At` a position, the bar wraps once with `Edge(start.screen)`. After a search
    from `Edge` it shows "No matches". If `git grep -n live_bottom -- crates` then names no reader outside
    `term_view*`, remove `TermView::live_bottom` and its tests.
- [ ] First, move `crates/jetty-ui/src/search.rs`'s `mod tests` (from `:388`) to `search/tests.rs`, unchanged. The
      count of `cargo test -p jetty-ui --lib search::` is unchanged. Commit:
      `refactor(jetty-ui): the search bar's tests move to their own file` (Refs #160).
- **Tests:**
  - jetty-protocol: update the golden bytes of `ClientMsg::Search` and `SearchVisible` (`golden.rs:621`, `:663`;
    they gain the `At` tag). Add a golden case for `Edge(Alternate)`, and a roundtrip for both variants.
  - jetty-term `src/tests/query.rs`:
    `search_chunk_from_the_edge_reaches_the_oldest_and_the_newest_cells`. Build `term()` fed past its history. Test
    both directions at budget 1, looping on `More`.
  - jetty-ui `search/tests.rs`: rewrite the tests that assert `edges().newest` / `edges().oldest` (today's `search.rs`
    `:564`, `:575`, `:582`, `:596`, `:605`) to expect `Edge(Primary)`. Add:
    - `a_search_from_the_edge_that_finds_nothing_does_not_wrap_again`: after one wrap, a `NotFound` or a `Gone` answer
      (the screen switched) gives "No matches" and sends nothing.
    - `gone_after_a_current_match_wraps_once_from_the_edge`.
    - `the_wrap_names_the_screen_the_search_started_on`: `start` on the alternate screen gives `Edge(Alternate)`.
    - Adversarial: an answer to a superseded id still sends nothing.
    - `SearchEdges::of` keeps its one-row and empty cases (`:881-895`, minus the `newest` asserts).
- [ ] Write the tests; the workspace fails to compile (`SearchFrom`).
- [ ] Implement across the crates. Bump `PROTO_VERSION` to the next free number, with a doc line: "`SearchQuery::from`
      is a `SearchFrom`: `Edge` searches from the end of the text the direction starts at." Run `cargo test
      -p jetty-protocol -p jetty-term -p jetty-server -p jetty-ui`: all pass.
- [ ] Show `the_wrap_names_the_screen_the_search_started_on` failing with the wrap sending `Edge(Primary)` always,
      and the wrap tests failing with it sending `At(start)`, then revert. Untouched check,
      `scripts/check.sh`. Commit:
      `feat(jetty-protocol,jetty-term,jetty-server,jetty-ui)!: a search wraps from the edge of the text (protocol N)`
      (Refs #160).

## Task 7: vt-diff's history checks and a test name (#401, #488)

- **Files:** `tools/vt-diff/src/fuzz.rs` (`check_stream` `:179`), `src/engine/mod.rs` (`Snap::diff` `:103`),
  `src/measure.rs:410`, `tests/fuzz.rs`.
- **Requirements:**
  - `check_stream` keeps the last snapshot's `history`. After each `Step::Bytes`, a history over
    `max(SCROLLBACK, the history before)` is a `Property::History` violation, and the detail names both numbers. A
    `Step::Resize` keeps the `history_limit` check.
  - `Snap::diff`: when the screens have the same height (`lines.len() - history` equal) and only the history
    lengths differ, the line is `history: {a} {n} {b} {m}`. `size:` remains for a different screen height. Update
    the doc's list of kinds.
  - `payloads_are_the_five_plan_b_payloads` becomes `bench_payloads_are_five_named_streams_of_a_mebibyte_or_more`.
- **Tests:**
  - `tests/fuzz.rs`: a new fault, `GrowsPastItsScrollback`, wraps `JettyVt::new(cols, rows, 2 * SCROLLBACK)`, so it
    stays under jetty-vt's `history_limit`. `the_history_property_fails_on_an_engine_whose_pushes_grow_past_the_scrollback`
    expects `Property::History`. It passes today's check: show that once before the change.
    `jetty_vt_survives_random_streams` (with resizes) still passes.
  - `engine/mod.rs`: `diff_labels_name_the_engines_given` keeps its `size:` lines (its `snap(0, ["x"])` and
    `snap(1, ["x"])` differ in screen height). New `a_history_only_difference_is_its_own_kind`: `snap(0, ["x"])`
    against `snap(1, ["h", "x"])` gives exactly `["history: a 0 bb 1"]`, and with the arguments swapped
    `["history: a 1 bb 0"]`.
- [ ] Write the tests; run `cargo test -p vt-diff`: the new fault passes, which is the failure to show, and the diff
      test fails.
- [ ] Implement; `cargo test -p vt-diff` passes. Untouched check, `scripts/check.sh`. Commit:
      `test(vt-diff): history may not grow past the scrollback between resizes; a history-only difference has its own kind`
      (Refs #401, #488).

## Task 8: vt-diff conformance runner follow-ups (#117)

- **Files:** `tools/vt-diff/src/inventory.rs` (`:88` and `cells`), `src/spec/expect/parse.rs` (`cell_expect`),
  `src/spec/mod.rs` (`:28`, `:164`), `src/spec/tests.rs` (`:170-184`), `src/conformance/{mod.rs,ratchet.rs,compare.rs}`,
  `src/main.rs`, `tests/conformance.rs`.
- **Requirements, each with its test in the module's existing tests:**
  - A separator row is any table row whose cells are all `:?-+:?`. Test: a `|:--|---:|` table reads its row, not
    "unknown tier".
  - `\\|` is an escaped backslash, then a cell break; `\|` stays an escaped pipe. Test both in one row.
  - Test the short-row error ("row has no tier cell").
  - Duplicate `attrs` names are a spec error ("duplicate attribute").
  - `load_dir`'s test removes its directory through a drop guard, so a failing assertion leaves nothing.
  - A test reaches `compare.rs:116` ("outside the screen") with a snapshot smaller than the case.
  - `spec::RESERVED_FILES` uses `KNOWN_FAILURES_FILE` and `NOT_ENGINE_FILE`. `load_known_failures`' and
    `parse_file`'s `toml` parameters are renamed `text`.
  - Test that an unknown field in `not-engine.toml` is an error.
  - New `pub fn conformance::problems(dir: &Path, engines: &[Box<dyn EngineUnderTest>]) -> Result<Vec<String>, Error>`:
    `require_exact` plus `audit`, as `failures_match_known_failures` computes them today. That test calls it.
    `main.rs`'s `conformance()` prints the problems and bails when there is any. Test
    `problems_reports_an_unexcused_failure`: a temp directory (drop guard) with one case jetty-vt fails and an empty
    `known-failures.toml` gives one problem; adding the exact entry gives none.
- [ ] Write the tests; run `cargo test -p vt-diff`: the new ones fail. Implement; all pass.
- [ ] `cargo run -p vt-diff -- conformance; echo $?` prints `0` on the real corpus. `corpus/` is not edited.
- [ ] Untouched check (`tools/vt-diff/corpus` included), `scripts/check.sh`. Commit:
      `fix(vt-diff): the conformance runner's minor follow-ups` (Refs #117).

## Task 9: vt-reference classifies kept history as intended (#401)

- **Files:** `tools/vt-reference/src/differential.rs` (`classify`, `render`, `Class`), `src/differential/tests.rs`.
  The crate is outside the workspace (ADR-0059); its gate is `scripts/check-vt-reference.sh`.
- **Requirement:** `Class::Intended`, listed after `ReferencesDiffer`. A case where the references agree and every
  jetty-vt difference line is a `history:` line in which jetty-vt holds more is `Intended`. `render` lists it under
  "jetty-vt keeps rows a reflow kept (intended)" and counts it in the summary line.
- **Tests (beside `two_engines_define_the_classes_by_what_is_left`, with a `snap` helper that takes a history):**
  - jetty-vt history 3, the references 1, same screen → `Intended`.
  - Adversarial: jetty-vt holds less → `Lead`.
  - Adversarial: jetty-vt holds more and a text line differs → `Lead`, with both lines.
- [ ] Write, fail, implement. Run `scripts/check-vt-reference.sh`. If it cannot build (the reference engines' git
      sources unreachable offline), revert this task, record NOT MEASURED in the ledger, and leave #401's third
      bullet open on the issue.
- [ ] Commit: `feat(vt-reference): jetty-vt keeping a reflow's history is an intended difference` (Refs #401).

## Task 10: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Run `git log --oneline <old-base>..main --` over this plan's
      files, and look for another plan that touched them. If `PROTO_VERSION` moved, take the next free number and
      amend Task 6's doc line and commit subject. Rebuild; `scripts/check.sh` with every count; the untouched check;
      `scripts/check-vt-reference.sh` if Task 9 landed.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, each ruling. Commit:
      `docs(plans): the vt handoff plan's ledger of rulings` (Refs #397).
- [ ] Land: `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`.
- [ ] Issues (`<sha>` is the landed one):
  - close #397, #385 and #160, each with `landed in <sha>: <one line>`;
  - close #401 if Task 9 landed, else comment on what landed and what is left;
  - comment on #117: what landed, and what is left (coverage granularity, after the docs batch);
  - comment on #402: the two jetty-vt files split, and the render file left;
  - comment on #446 and #488 naming the jetty-vt and vt-diff hits fixed.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md` § Retiring:
  - walk each section;
  - what shipped already lives in jetty-vt.md, the code docs and the protocol doc;
  - every open item becomes an issue or an issue comment;
  - `git grep -n 2026-12-14-vt-handoff` and de-link each hit;
  - delete the file, naming the sha that holds its last version in the commit message;
  - land that commit with `scripts/land.sh`.
- [ ] Remove the worktree and the `plan/vt-handoff` branch. Report: the ledger, the counts, and any NOT MEASURED.

## Ledger of rulings

Base 9d392348, rebased onto 5196d6d7. Task 0 gate: `scripts/check.sh` exit 0, cargo Passed: 6265, Failed: 0, Ignored:
40; vt-reference Passed: 27, Failed: 0. Final gate after the rebase: cargo Passed: 6334, Failed: 0, Ignored: 40;
script tests Passed: 253, Failed: 0; cargo deny ok; vt-reference Passed: 35, Failed: 0. `PROTO_VERSION` 29 → 30
(main still at 29).

Pre-flight: every claim held. No fed sequence resizes (only `Terminal::resize`), so `Step::Resize` is the only
exempt step. Commits since aba7ddb1 moved no task. The #117 masking, doc-column and `USAGE` items were already done.

Each ruling: what was decided — why — cost if wrong.
- Task 1: state_vt's `shared.rs` cut would be ~430 lines, so its tail is `carried.rs`; `all_text` and
  `assert_text_round_trips` became shared `pub(super)` helpers — the ~400-line rule binds over the suggested cuts — a
  file rename.
- Task 2: the random test's bound reads the primary screen's history, not `terminal.grid()` (which follows the active
  screen) — the bound is about the primary — none. An extra test, a mark on a wide cell, stands for the adversarial
  case — explicit beats implicit — one small test.
- Task 3: the plain skip (`held_rows`) passed every cut case; no other writer change. § "The cap after a reflow" was
  left until the fix wave, which edited its round-trip sentence.
- Task 5: `Terminal::search` takes `from: impl Into<SearchFrom>` with `From<Position>` — the untouched bench
  `crates/jetty-vt/benches/search.rs` passes a `Position` — a signature shim to revert later (issue filed). A `from`
  that makes the search cover its whole line counts that line toward the budget — the budget-1 resume needs it —
  none. The engine's new tests are `tests/search/edges.rs` — `tests/search.rs` would pass 400 lines — none.
- Task 6: `jetty_term::Chunk<T, M = Pos>`, and `search_chunk`'s `More` carries `SearchFrom::At` — the untouched bench
  `crates/jetty-term/benches/pipeline.rs` loops `from = query.from … More(next) => from = next` — a defaulted type
  parameter to revert later (same issue). A no-match search at the live bottom wraps once before "No matches" — the
  decision table accepts this cost — one round trip.
- Task 7: vt-diff's per-step bound skips a step that toggles an alternate-screen mode and takes its snapshot as the
  new baseline — a `Snap` shows only the active screen, so leaving the alternate shows the primary's older history
  (the brief's check failed 6 seeds) — a push regression confined to a switching step is missed by the fuzz; jetty-vt's
  random test still bounds the primary every step.
- Task 9 / final review: `Class::Intended` first matched any history-only surplus; the final review measured a
  non-reflow lead (`\x1b[?1049h\x1b[?47l\x1b[S` at 16x5) filed as intended. It now needs a narrowing resize, the
  references at their cap and jetty-vt holding more on every line, and the fuzz report prints and counts it. A probe
  confirmed a real narrowing of a full history is still Intended.
- Closing rule (owner, relayed by the orchestrator): related follow-ups done before landing. Done: the fix wave's
  items (pin CRLF-proof unescape and message; a dropped row's owed tab-start shift; `checked_sub`; `observe.rs` and
  jetty-server query tests split; a forward past-cell test; driver, jetty-ui and vt-diff docs; `saturating_sub`;
  corpus file names owned by `spec`; the corpus run once; every "Review focus N" in apps/, the router tests and
  jetty-drainbench). The untouched list's apps/ and router entries were relaxed for those comment lines only — the
  wave-1 branches they guarded had landed and no in-flight or queued plan touches them — a comment-line conflict at
  worst.
- Deferred to issues, not done: jetty-ui `app/keys.rs` and overview plan ids (#446, #488; the queued UI structure
  pass rewrites them); `host_config_defaults_to_the_plan_values` (#488; in-flight context follow-ups own that file);
  jetty-ui `search/tests.rs` at 572 lines (the UI structure pass's Task 14 owns search.rs splits); a corpus case for
  the past-cell and `Edge` rule (the corpus is the docs batch's).
- `docs/engineering/jetty-vt.md` took two lines beyond the plan's three spots (a pin's legitimate break; the round
  trip sentence at "The cap after a reflow") — the docs batch #497 is an open issue, not a branch — a two-line
  conflict for it.
- A pin's legitimate break: the doc states the rule (record an exception beside the pin, never delete it); the
  per-pin excused-fields mechanism is not built (`Observed` is not `Clone` and the check ends in a full `assert_eq`)
  — an issue tracks it.
- No repo-root `.gitattributes`: a repo-wide file is the owner's, and the unescape fix makes the pin CRLF-proof.
- The fix wave ran `scripts/check.sh` once per batch of commits; the rebased tree's gate above is the evidence. One
  flake seen once: `jetty-keeper-app keeper::tests::per_terminal_lines_are_not_logged_at_info` (6 of 6 reruns pass;
  issue filed).
