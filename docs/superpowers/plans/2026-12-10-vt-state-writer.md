# jetty-vt State Writer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `jetty_vt::Terminal::state_as_vt()` returns bytes that, fed to a fresh terminal built from the same `Config`,
recreate every piece of observable state, so a server upgrade can carry each terminal's screen as plain VT (#371).

**Architecture:**
- **A writer, not a snapshot.** One new module, `crates/jetty-vt/src/state_vt/` (`mod.rs` plus one file per family:
  `cells.rs`, `rows.rs`, `modes.rs`, `screen.rs`, `pending.rs`), reads `State` and writes sequences the engine
  already parses. No new parser behaviour; no serde; no new dependency.
- **Order of output** (each task fills its part):
  1. Primary screen: history rows, then grid rows, as text with SGR, OSC 8, OSC 133 marks and OSC 7 stamps, CRLF
     between rows that do not wrap and nothing between rows that do (autowrap recreates `wraps` and
     `LeadingSpacer`).
  2. The primary's per-screen state: saved cursor (DECSC), kitty stack.
  3. If the alternate screen is active: the switch Task 5 settles on (the mode whose hooks leave the primary's saved
     cursor as written), then its rows, its saved cursor and its kitty stack.
  4. Shared state: tab stops, charsets, margins, cursor style, title stack and titles, cwd, modes (origin, autowrap,
     IRM and LNM last, because they change how earlier bytes print), pen (SGR + link), cursor position and pending
     wrap.
  5. The unfinished sequence, reconstructed from the parser's state.
- **The round trip is the test.** A test-only projection, `observe(&Terminal) -> Observed`, destructures every field
  of `State`, `Screens`, `Screen`, `Grid`, `Row`, `History`, `Modes`, `TitleState` and `Parser` (as
  `State::reset` already does), so a field added later does not compile until the projection says whether it round
  trips. Styles and links are compared resolved (`Style`, `Link`), never by interned id.

**Tech Stack:** Rust 1.100, edition 2024; `jetty-vt` only (deps `regex-automata`, `thiserror`, `unicode-width`;
dev-dep `criterion`). No new dependency.

**Spec:** ADR-0037 (`docs/adr/0037-a-keeper-holds-terminals-and-upgrades-hand-them-over.md`, "The handoff" step 3)
and issue #371 (`gh issue view 371`). **Binding:** `docs/engineering/standards.md` (§2, §3),
`docs/engineering/jetty-vt.md` (scope, "Why it is shaped this way", invariants).

## Global Constraints

- `jetty-vt` stays pure: no Jetty crate, no `serde`, no I/O, `#![forbid(unsafe_code)]` (`src/lib.rs`).
- No allocation or work added to `Terminal::feed` or the parser's per-byte path: the writer reads state only when
  called.
- The public API grows by exactly one method, `Terminal::state_as_vt(&self) -> Vec<u8>`, listed in `src/lib.rs`'s
  curated re-exports if a type is needed (none is planned), plus `jetty_term::TermState::state_as_vt` (Task 7).
- The target terminal is built with the same `Config` (size, scrollback, identity, replies, features); the writer
  documents this precondition and does not encode the size.
- The gate is `scripts/check.sh`; this is a feature plan (standards §6): one criterion bench run is recorded, no perf
  gate.

## Owner decisions taken by this plan

| # | Decision | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| 1 | The bytes of an unfinished sequence | **Reconstruct them from the parser's state** (`Parser::pending_bytes`): CSI params, marker and intermediates, an ESC's intermediates, the OSC buffer, a DCS header, and a partial UTF-8 code point are all held already. No per-byte cost. | Keep a raw tail buffer in the parser: a copy of every escape sequence's bytes on the hot path, against standards §1.4. |
| 2 | DCS data in progress | **The header only.** The engine discards DCS data (`dcs_put` is a no-op), so nothing else exists to carry. `Hooked::Iterm2Sync` is recreated by its header. | — |
| 3 | `last_printed` (what `REP` repeats) | **Not carried; deliberate.** Recreating it means printing a character, which changes a cell. The window in which a program sends `REP` right after a handoff pause, with no other byte between, is negligible. The projection names the field and skips it with this reason. | Carrying it needs a print-and-restore dance that the round trip would have to special-case. |
| 4 | State of the inactive screen that a switch overwrites (cursor, margins, tab stops, charsets) | **Not carried; unobservable** (`Screens::switch_to` copies them from the screen being left). Only `saved` and `kitty` are per screen. | — |
| 5 | Transient host state: `Viewport`, `Damage`, `Seen`, `SyncState`'s deadline, the interning tables' bookkeeping | **Not carried.** The new server's window starts at the bottom, fully damaged. Mode `?2026` itself is carried. | — |
| 6 | Tab stops' representation (`stops`, `tracked`, `defaults_beyond`) | **Compared by behaviour:** the projection lists the stops at every column up to the width, then whether defaults continue beyond. Writing `TBC 3` then `HTS` per stop may leave a different but equivalent representation. | Comparing the raw fields would force the writer to reproduce internal bookkeeping. |
| 7 | `TAB_START` on cells (copy restores the tab) | **Carried:** rows are written with `HT` where a cell has `TAB_START`, under the default stops, before the real stops are set (Task 4 sets stops after content). | Dropping it changes copied text after an upgrade. |

## Review Focus

1. **A wide character at the last column of a wrapping row** (`LeadingSpacer`): the round trip must recreate the
   spacer and the wrap, not move the character. Pinned in Task 2.
2. **Blank cells that carry a background** (an erase with a colored pen) versus cells holding a space: both must come
   back with the same character and style. Pinned in Task 2.
3. **The alternate screen active over a primary with full scrollback**: switching must not push the primary's rows
   or clear them. Pinned in Task 5.
4. **Origin mode with margins**: the final cursor position is relative to the margin; writing it before or after
   `?6h` in the wrong order moves the cursor. Pinned in Task 4.
5. **Marks with an exit status and a cwd stamp on a row that does not start at column 0**: OSC 133 A forces a fresh
   line, so writing a mark mid-row would split the row. Pinned in Task 3.

## Ledger

The executor keeps rulings (deviations, with reason and cost if wrong) here and reports them when the plan ends.

---

### Task 0: Pre-flight

- [ ] **Step 1:** Read ADR-0037, `docs/engineering/jetty-vt.md` and this plan. Confirm each fact this plan relies on,
  recording any that changed in the Ledger:
  - `Terminal` has fields `parser`, `hooked`, `state`, `seen` (`src/terminal.rs`); `State::reset` destructures every
    field (`src/state/mod.rs`).
  - `Screens::switch_to` copies cursor, margins, tabs and charsets from the screen being left (`src/state/screens.rs`).
  - Row soft-wrap is `Row.wraps`; marks, exit status, cwd stamps and zero-width chars live on `Row`/`Extras`
    (`src/grid/row.rs`).
  - The parser can rest outside Ground between feeds and keeps params, marker, intermediates, the OSC buffer and
    UTF-8 state (`src/parser/`).
  - No `PartialEq` on `State`, `Grid`, `Row`, `History`.
- [ ] **Step 2:** `cargo test -p jetty-vt` and record the counts ("Passed: N, Failed: 0") in the Ledger.

### Task 1: The writer's skeleton, the projection and the round-trip helper

**Files:**
- Create: `crates/jetty-vt/src/state_vt/mod.rs`, `crates/jetty-vt/src/state_vt/tests.rs`,
  `crates/jetty-vt/src/state_vt/observe.rs` (`#[cfg(test)]`)
- Modify: `crates/jetty-vt/src/lib.rs` (module), `crates/jetty-vt/src/terminal.rs` (the method)

**Interfaces:**
- Produces: `impl Terminal { pub fn state_as_vt(&self) -> Vec<u8> }` (rustdoc: the precondition on `Config`, and
  that the bytes are VT a fresh terminal parses).
- Produces (test-only, `pub(crate)`): `fn observe(t: &Terminal) -> Observed` (`Observed: Debug + PartialEq`) and
  `fn assert_round_trips(config: &Config, input: &[u8])`: feeds `input` to a terminal, writes its state, feeds the
  bytes to `Terminal::new(config.clone())`, and `assert_eq!`s the two projections, printing the first differing
  field and the written bytes escaped.
- `Observed` covers, for each screen: history rows and grid rows (per cell: char, `CellKind`, resolved `Style`
  including the resolved `Link{id, uri}`, `TAB_START`; per row: `wraps`, `marks`, `exit_status`, `cwd`,
  `zero_width`), `saved` (cursor, pen resolved, pending wrap, charsets, origin), `kitty`. Once: the active screen,
  the active screen's cursor (row, col, pending wrap, resolved pen), margins, tab stops (decision 6), charsets,
  `Modes`, `CursorStyle`, `TitleState`, `cwd`, and the parser's pending bytes (Task 6 fills it; until then the
  projection records `parser_at_ground: bool`).
- Each struct is read by a `let Struct { a, b, .. } = ...` with **no `..`**; skipped fields are bound to `_name`
  with a comment naming the decision that skips them.

- [ ] **Step 1: Write the failing tests** in `state_vt/tests.rs`:
  - `an_empty_terminal_round_trips`: `assert_round_trips(&Config::new(Size::new(20, 5)), b"")`.
  - `plain_text_and_the_cursor_round_trip`: input `b"hello\r\nworld"`, then `b"\x1b[3;7H"`.
- [ ] **Step 2:** `cargo test -p jetty-vt state_vt` fails to compile (no `state_as_vt`).
- [ ] **Step 3:** Implement `state_as_vt` writing grid rows as text and the final CUP; implement `observe`.
- [ ] **Step 4:** Both tests pass; `cargo test -p jetty-vt` counts recorded.
- [ ] **Step 5:** Commit `feat(jetty-vt): write a terminal's screen as VT bytes that recreate it (Refs #371)`.

### Task 2: Cells, rows and history

**Files:** Create `crates/jetty-vt/src/state_vt/cells.rs`, `crates/jetty-vt/src/state_vt/rows.rs`; tests in
`state_vt/tests.rs`.

**Interfaces:** Consumes Task 1's `assert_round_trips`. Internal: `fn write_row(out: &mut Vec<u8>, row: &Row,
styles: &Styles, links: &Links, pen: &mut Style)` writes only SGR/OSC 8 changes between cells.

- [ ] **Step 1: Write the failing tests** (`Config` 10×4, scrollback 6 unless named):
  - `every_sgr_attribute_and_color_round_trips`: bold, faint, italic, inverse, hidden, strike; every underline
    style with an RGB and an indexed underline color; slow and rapid blink; fg/bg default, indexed (incl. 8-15 and
    200) and RGB.
  - `wide_chars_and_their_spacers_round_trip`: `"a中b"`; and `"abcdefghi中"` on width 10 (the wide char wraps,
    leaving a `LeadingSpacer`).
  - `combining_marks_round_trip`: `"e\u{301}"` and a cell with 3 combining marks.
  - `wrapped_and_unwrapped_rows_round_trip`: a 25-char line on width 10, then `\r\n`, then a short line.
  - `blank_cells_with_a_background_round_trip`: `"\x1b[44m\x1b[K"` on a row, and a row holding spaces on a colored
    background; both keep their char and style.
  - `tab_start_cells_round_trip`: `"a\tb"`, compared including `TAB_START` and the text `Terminal::text` yields.
  - `history_rows_round_trip`: 9 lines on a 4-row screen (5 in history); and 20 lines with scrollback 6 (eviction).
- [ ] **Step 2:** Each fails with a projection difference.
- [ ] **Step 3:** Implement. History and grid rows are written top to bottom as one stream; the engine's own scrolling
  pushes rows into history. Never use `ED 2` (it pushes the screen into history).
- [ ] **Step 4:** All pass; record counts.
- [ ] **Step 5:** Commit `feat(jetty-vt): the state writer carries cells, wraps and history (Refs #371)`.

### Task 3: Links, marks, cwd and titles

**Files:** Modify `state_vt/rows.rs`, `state_vt/mod.rs`; tests in `state_vt/tests.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `links_with_and_without_ids_round_trip`: two OSC 8 links sharing a URI with different ids, one without an id,
    spanning a wrap.
  - `marks_exit_status_and_cwd_stamps_round_trip`: OSC 7 `file://host/a`, then `OSC 133;A`, a prompt, `OSC 133;B`,
    a command, `OSC 133;C`, output, `OSC 133;D;3`, then OSC 7 `file://host/b` and another prompt; the final cwd is
    `b`, the first row's stamp is `a`.
  - `a_mark_on_a_row_whose_prompt_starts_mid_row_round_trips` (Review Focus 5): output `"xx"` with no newline, then
    `OSC 133;A` (the engine moves to a fresh line); the round trip recreates the same rows, not an extra one.
  - `titles_and_the_title_stack_round_trip`: OSC 2 "one", OSC 1 "icon", `CSI 22 t`, OSC 2 "two"; the stack depth and
    both titles match.
- [ ] **Step 2:** Each fails.
- [ ] **Step 3:** Implement: a row's marks and stamps are written at column 0 of that row before its text (an OSC 7
  with the row's stamp first when it differs from the last one written); final OSC 7 is the terminal's `cwd`;
  titles: oldest stack entry first, each pushed with `CSI 22 t`, then the current pair.
- [ ] **Step 4:** All pass.
- [ ] **Step 5:** Commit `feat(jetty-vt): the state writer carries links, shell marks, cwd and titles (Refs #371)`.

### Task 4: Modes, cursor, margins, tab stops, charsets, saved cursor

**Files:** Create `state_vt/modes.rs`, `state_vt/screen.rs`; tests in `state_vt/tests.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `every_dec_mode_round_trips`: for each `DecMode::ALL` except 47/1047/1049 (Task 5), set it alone and round trip;
    then all at once.
  - `ansi_modes_round_trip`: IRM and LNM, set after some text (they must not change how the written rows print).
  - `mouse_tracking_and_encoding_round_trip`: each tracking enum value with each encoding.
  - `keypad_and_modify_other_keys_round_trip`.
  - `cursor_style_round_trips`: each shape with blink on and off.
  - `pending_wrap_round_trips`: 10 chars on width 10, no newline.
  - `margins_and_origin_mode_round_trip` (Review Focus 4): `CSI 2;4 r`, `CSI ? 6 h`, `CSI 2;3 H`.
  - `tab_stops_round_trip`: `CSI 3 g`, stops at 3 and 7 set with HTS.
  - `charsets_round_trip`: `ESC ) 0`, `SO`; and `ESC ( 0` with GL 0.
  - `the_saved_cursor_round_trips`: pen, pending wrap, charsets and origin saved by `ESC 7`, then changed.
  - `the_pen_and_open_link_round_trip`: SGR set and an OSC 8 link open at the end.
  - `the_kitty_stack_round_trips`: push 1, push 3, set 5 (`CSI = 5 u`).
- [ ] **Step 2:** Each fails.
- [ ] **Step 3:** Implement the order in the Architecture's step 4. Tab stops: `CSI 3 g` then `HTS` at each stop,
  after all rows are written (decision 7).
- [ ] **Step 4:** All pass.
- [ ] **Step 5:** Commit `feat(jetty-vt): the state writer carries modes, cursor, margins, tabs and charsets (Refs #371)`.

### Task 5: The alternate screen

**Files:** Modify `state_vt/mod.rs`, `state_vt/screen.rs`; tests in `state_vt/tests.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `the_alternate_screen_over_a_full_primary_round_trips` (Review Focus 3): 12 lines on a 4-row screen with
    scrollback 6, `CSI ? 1049 h`, text on the alternate screen; both screens, the primary's history and both saved
    cursors match.
  - `each_alternate_switch_mode_round_trips`: entered by 47, by 1047 and by 1049; mode bits as the engine left them.
  - `kitty_stacks_per_screen_round_trip`: a push on each screen.
  - `leaving_the_alternate_screen_after_a_round_trip_restores_the_primary`: round trip while on the alternate
    screen, then feed `CSI ? 1049 l` to both terminals and compare again.
- [ ] **Step 2:** Each fails.
- [ ] **Step 3:** Implement; the mode hooks run on `?1049h` (`dispatch/modes.rs`), so choose the switch that leaves
  the primary's saved cursor as written. Record the choice in the Ledger.
- [ ] **Step 4:** All pass.
- [ ] **Step 5:** Commit `feat(jetty-vt): the state writer carries the alternate screen (Refs #371)`.

### Task 6: The unfinished sequence

**Files:** Create `state_vt/pending.rs`; modify `crates/jetty-vt/src/parser/mod.rs` (a `pub(crate)` accessor);
tests in `state_vt/tests.rs`.

**Interfaces:** Produces `impl Parser { pub(crate) fn pending_bytes(&self, out: &mut Vec<u8>) }` and the
projection's `parser_pending: Vec<u8>`.

- [ ] **Step 1: Write the failing tests.** Helper: feed `a` to terminal X, round trip into Y, then feed `b` to both
  and compare. Cases (`a` | `b`): `"\x1b["` | `"31mX"`; `"\x1b[1;"` | `"4H"`; `"\x1b[?"` | `"25l"`;
  `"\x1b[>4;"` | `"2m"`; `"\x1b(" ` | `"0q"`; `"\x1b]2;par"` | `"tial\x07"`; `"\x1bP=1s"` | `"\x1b\\"`;
  `"\xe4\xb8"` | `"\xad"` (中 split); `"\x1b[38:2::1:2"` | `":3mX"` (sub-parameters).
- [ ] **Step 2:** Each fails.
- [ ] **Step 3:** Implement `pending_bytes` per parser state; it writes nothing at Ground with no UTF-8 pending.
  An OSC whose buffer was truncated writes the kept bytes (the rest was already dropped).
- [ ] **Step 4:** All pass.
- [ ] **Step 5:** Commit `feat(jetty-vt): the state writer carries an unfinished sequence (Refs #371)`.

### Task 7: Random round trips, `jetty-term`, the bench and the docs

**Files:** Modify `crates/jetty-vt/src/terminal/random.rs`, `crates/jetty-term/src/term.rs`,
`docs/engineering/jetty-vt.md`; create `crates/jetty-vt/benches/state_vt.rs` and its `[[bench]]` entry.

**Interfaces:** Produces `impl TermState { pub fn state_as_vt(&self) -> Vec<u8> }` (pending OSC 99 chunks are not
carried: notification assembly in progress is transient; say so in its rustdoc).

- [ ] **Step 1:** In `random.rs`, add `random_feeds_round_trip_through_the_state_writer`: same seeds and generator;
  every 50 steps, round trip and compare projections, panicking with the seed and step. Run it; any failure is a
  writer bug to fix in the owning task's module (record each in the Ledger).
- [ ] **Step 2:** `jetty-term` test `state_as_vt_matches_the_engine`: a `TermState` fed some text returns the same
  bytes as its engine.
- [ ] **Step 3:** The bench writes a 200×50 terminal with 10 000 rows of mixed-style history; record the median in
  the Ledger (feature plan: no threshold; a suspected cost becomes a `perf` issue).
- [ ] **Step 4:** `docs/engineering/jetty-vt.md`: a short section "The state writer": what it carries, what it
  deliberately does not (decisions 3-5), and the rule: **new state needs its sequence; the projection's exhaustive
  destructuring makes a new field fail to compile until it says so.**
- [ ] **Step 5:** `scripts/check.sh` passes; record the counts.
- [ ] **Step 6:** Commit `feat(jetty-term): TermState exposes the state writer; docs (Refs #371)`, land with `scripts/land.sh`, then close #371 by hand with the sha.
