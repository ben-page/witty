# witty-vt: the state writer

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## The state writer

`Terminal::state_as_vt` (`state_vt/`) returns bytes that recreate the terminal's state in a fresh terminal built from
the same `Config`, so a server upgrade hands each terminal over as plain VT (ADR-0037). The bytes do not carry the
`Config` (size, scrollback, identity, replies, features): the receiver builds the same one. The writer reads the state
and the parser only when called and writes only sequences the engine already parses; `feed` does no extra work for it.
`witty-term` exposes it as `TermState::state_as_vt`, which does not carry OSC 99 chunks still being assembled.

Replay starts with mode 2027 off so adjacent characters keep their original cells. When clustering
is the configured default, the writer first disables it. The receiving adapter also starts replay
with clustering off to handle older snapshots or a changed preference. Each stored cluster enables
the mode for its own trailing characters. After the rows, the writer restores the program’s mode.
A later full reset uses the receiving server’s preference.

**Output order.**

1. The primary's saved cursor (`ESC 7`, or `?1048h` when `?1048` is set, which saves the same) and its kitty keyboard
   stack, on the blank screen: a saved pending wrap is made by printing a placeholder in the last column, erased
   after the save.
2. The primary screen's history rows, then its grid rows, as one stream from the top-left cell: text with SGR and
   OSC 8; CRLF after a row that does not wrap and nothing after one that does, so autowrap recreates the wrap, and a
   wide character printed in the last column recreates a leading spacer; a tab start as an HT under the default stops,
   and one in the last column, where no HT starts, made in the column to its left and moved there with ICH (on a row
   that wraps, from the next row, once its first character has made the wrap); a row's shell marks after its text, a
   prompt as `OSC 133;P` (`A` starts a fresh line, which would split the row), with an `OSC 7` first when the mark's
   stamp differs from the last one written. A flagged row also gets `OSC 633;P;WittyElsewhere=1 ST` after its text, even without
   marks. Only that exact first property sets the flag. It records no mark or folder and cannot clear a flag.
   A row's marks go in the order the shell wrote them: D, C, P, B. The D has the option `WittyRow=1`: it restores the
   row's exit status and flags no command. A failed command's rows get `OSC 633;P;WittyFailed=1 ST` on the first and
   `=2` on the others, which flag the row and nothing else.
3. The alternate screen, active or not, because `?47` and `?1049` leave its text, saved cursor and kitty stack behind:
   entered with `?47h`, its saved cursor and kitty stack, its rows, then left with `?47l` when the primary is active.
   When the alternate is active, a `CUP` to the primary cursor's place comes before the `?47h`: the switch leaves the
   primary's cursor there, and a resize's reflow is anchored to it. The margins and origin mode are still the defaults,
   so the row is absolute, and the `CUP` ends any pending wrap.
   `?47` only switches: `?1049h` would save over the primary's saved cursor, and `?1047l` and `?1049h` clear the
   alternate screen.
4. The active screen's shared state, after all text: tab stops, margins, cursor style, the title stack and titles, the
   working directory, the modes that change nothing printed, origin mode, the cursor's place and pending wrap (`ESC 8`
   when the screen's save holds the cursor, else the cell under it printed again), then what that print needs set
   after it: the character sets, autowrap, IRM and LNM, and the pen. The writer then restores indexed and dynamic color overrides.
5. The unfinished sequence, rebuilt from the parser's state: CSI parameters and intermediates, an OSC buffer, a partial
   UTF-8 character or a DCS header. For enabled DECRQSS and XTGETTCAP queries the dispatcher also supplies the
   bounded payload, including an invalid marker for a rejected request. It goes before any pending ESC. This keeps
   the eventual reply in order without replaying an embedded bell. Other DCS strings carry only their header.

Tab stops round trip by behaviour within the width (the stop at each column, and whether the defaults continue past
the width), not by their representation.

**Not carried, deliberately.**

- Whether new text comes from elsewhere. The new server asks the PTY again before feeding output.
- `last_printed`, what `REP` repeats: recreating it means printing a character, which changes a cell.
- The inactive screen's cursor, margins, tab stops and character sets: a switch overwrites them with the active
  screen's, so nothing observes them. The exception is the primary's row and column while the alternate screen is
  active, which a resize's reflow is anchored to; its pending wrap, pen and the rest are not carried.
- The base palette comes from the current host profile. Mode 5 and theme subscriptions are carried with the modes.
- The cell size and whether a size report is owed (mode 2048). `TermState::from_vt` owes every subscriber one report.
- Host state a new server starts fresh: the viewport (at the bottom), damage (full), what the host last saw (`Seen`),
  a synchronized update's deadline (mode `?2026` itself is carried, so the receiver starts a fresh hold: a frozen
  frame for up to the hold limit after an upgrade), the interning tables' bookkeeping (styles and
  links are carried resolved), and history's absolute line numbers (they name positions for the current host only;
  the wraps that make the lines are carried).
- Tab stops past the current width: `TabStops` keeps them across a shrink, but no sequence addresses a column past
  the width, so a stop cleared or set there is lost, and the source and the receiver differ once both grow back.
- A tab start in the last column on a one-column screen (no column to its left to make it in), or in a wrapped row
  on a one-row screen (the wrap into the next row, which makes the move, has scrolled the row away): copied text holds
  a space in its place.
- What a live pending wrap the screen's save does not hold cannot keep, as printing its cell again makes the wrap:
  on a leading spacer, which no print leaves a wrap pending on (a scroll under a pending wrap, `SU`, makes one), the
  wrap, so the cursor is placed without it; on a tab start (ICH, a shrink or `ESC 8` leaves one under a wrap), the
  tab start, which the print clears, so the wrap is kept.
- History rows a reflow kept over the cap ([storage](storage.md), The cap after a reflow): the writer writes only the
  newest `cap` rows, all that a receiver held to its cap keeps, and the projection compares those.
- A held row's start in its line (`Row::history_start`): `History`'s bookkeeping, not the row's content; `History`
  sets it again as each row is pushed into the receiver's history.

**Events.** Parsing the bytes makes the receiver's engine emit events. The one reply is the report that enabling mode
2048 gives, which `TermState::from_vt` drops with the events (the writer writes no query).
The shell marks (a command end with its exit status, a prompt as `OSC 133;P`) replay history. The title, the icon
name and the working directory describe the restored state; neither `Terminal` nor `TermState` has getters for them,
so a receiver reads them from these events. What to do with the events is the handoff's policy (#384).

**New state needs its sequence.** The round trip's projection (`state_vt/observe.rs` and each type's `observe`)
destructures every field with no `..`, so a new field fails to compile until the projection says whether it round
trips; a skipped field is bound to `_` with its reason from the list above. Enforced by: the round-trip tests in
`state_vt/tests.rs` and the seeded random test, which checks the round trip as it runs. Each writing build's bytes for
a fixed input are pinned in `crates/witty-vt/testdata/state-vt/` and restored by every later build
(`every_pin_restores_as_this_build_reads_its_input`), so changing how the engine parses a sequence the writer writes,
or `MAX_OSC_BYTES`, is a handoff compatibility change. A legitimate break, a later build carrying state an older pin's
build did not write, fails the pin on that field: it is listed in that pin's `excused` in
`state_vt/tests/pinned.rs`, with the build and the reason; an excuse that no longer matches a difference fails the
check. A pin is never deleted.
