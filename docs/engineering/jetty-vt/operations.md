# jetty-vt: operations

Part of the engine doc; index: [jetty-vt.md](../jetty-vt.md).

## Print and string rulings

The corpus rules these against primary sources (xterm-snapshots fe8ad11, the VT100 user guide, Ghostty); each has
a corpus case in `tools/vt-diff/corpus/01-*.toml` with the quotes.

- **BEL inside a string rings the bell.** Inside DCS passthrough the byte is still `put` as data and also rings; inside
  APC, PM, SOS and an ignored DCS it rings (xterm `CASE_BELL`). Only OSC treats BEL as its terminator.
- **SUB cancels a sequence and prints U+2426**, the error glyph (xterm `CASE_SUB` for terminal id above 200). CAN prints
  nothing.
- **A wide character in the last column with autowrap off is dropped**, and the cursor stays (inventory; Ghostty).
- **A zero-width mark at column 0 is dropped**, also right after a soft wrap.
- **Combining marks are stored decomposed** in the cell's extras; xterm precomposes them (`normalizedChars`).

## Modes, replies, events and synchronized updates

Case rulings: `tools/vt-diff/corpus/03-*.toml`.

- **Replies** are built in `ops::reply` (device attributes, status and mode reports, text-area size) and, for the
  kitty query, in `ops::keyboard`. All go through `Ctx::reply`, which applies the `Config::replies` policy.
- **OSC payloads are reported raw** and the host validates them ([principles](principles.md) § Scope). The engine
  parses two: OSC 9;4 progress and OSC 50 cursor shape. It bounds one: titles (`MAX_TITLE_BYTES`,
  `TITLE_STACK_DEPTH`).
- **Synchronized updates.** The `?2026` flag records the program's request; `SyncState` holds presentation until the
  program ends the update, the host calls `flush_sync`, or a `feed` or `take_damage` whose `now` is at or past the
  deadline ends it. Each begin re-arms the deadline 1 s from its `now`, never past a cap 2 s after the first begin
  since a frame was last presentable (no hold pending at the start of a `feed` or `take_damage`), so an end and a
  begin in the same output cannot extend it. A hold that expired owes one frame: the next `take_damage` reports even
  if the same output began a new update. `sync_deadline` never passes the cap; expiry, like `flush_sync`, keeps
  `?2026` set; and `ops::resize` never touches the deadline. `sync_releases` counts holds released before their end
  (expiry or `flush_sync`), so a reader that does not take the damage can tell it has a frame to show.
- **One blink state.** DECSCUSR and `?12` both read and write `DecMode::CursorBlink`.
- **Resets.** RIS resets `State` in place (`State::reset`), building no grid: each grid blanks its rows and drops its
  scrollback, keeping its row buffers. It keeps the configuration (and with it the size), the titles and their
  stack, xterm's two resource-backed modes (`?1007`, `?1042`) and line numbering; everything else returns to what
  `State::new` makes, and a synchronized update ends, as `?2026l` does (its cap stays; #311). DECSTR acts on the
  active screen only; modes are terminal-wide.
- **Departures.** DECCOLM (`?3`) stores nothing and changes no text while xterm's `c132` (mode 40) is off, its
  default, so DECRQM `?3` reports reset; rio-vt and alacritty clear and home. `CSI 0 SP q` restores the host's cursor
  (`Unset`, steady), not xterm's blinking block (principle 3: xterm-256color's `Se` sends `CSI 2 SP q`). DECRQM
  reports xterm's permanently reset modes (ANSI 1, 5, 7, 10, 11, 13-19; DEC 8) as 4. Alternate scroll (`?1007`)
  defaults on, as Jetty users relied on with both earlier engines, and RIS keeps it (principle 3; xterm's
  `alternateScroll` defaults off). With the kitty switch off, set, push, pop and query do nothing and send nothing.
  An OSC 9 payload that starts with digits followed by `;` or its end is a ConEmu command, never a notification. The
  title stack's optional slot parameter makes a push or pop do nothing.

## Grid operations

- `ops::cursor` motion, `go_to`, DECSC/DECRC; `ops::scroll` margins, IND, NEL, RI, SU, SD; `ops::erase` ED, EL, ECH;
  `ops::edit` ICH, DCH, IL, DL, REP, DECALN, insert mode; `ops::tabs` HT, CHT, CBT, HTS, TBC; `ops::charset` SO, SI,
  designate; `ops::sgr` the pen and style collection. `state::tabs` holds the stops, `state::charset` G0, G1, GL and
  DEC Special Graphics (G2 and G3 are not kept: nothing invokes them).
- An operation changes the screen only through `Grid` and `Row` primitives, so no operation writes cells itself.
  Blanks are `Screen::blank()`: the pen's background only, never its attributes.
- Every span an erase, insert or delete cuts repairs the wide pair at each end (`Grid::clear_wide_pair`); half a
  wide character is never left behind. Erasing a row's last column clears its soft wrap (xterm clears it on every
  ECH; a partial erase does not end the line's text, principle 3); shell marks never change.
  The `Row` primitives keep the leading-spacer rule of [the invariants](architecture.md#invariants):
  `Row::delete_cells` (DCH) turns it into a blank before it shifts the row, and `Row::end_line` does the same to
  every wrap it clears because the row's continuation is gone (#280).
- **Pending wrap.** Cleared by CUU, CUD, VPR, CUF, HPR, CUB, CNL, CPL, CHA, HPA, VPA, CUP, HVP; DECSTBM when accepted;
  DECOM set or reset; IND, NEL, RI; ICH, DCH; IL and DL inside the region; ED 0, EL 0, ECH; DECALN; CR, LF, BS; and
  CBT (principle 3: xterm's `TabToPrevStop` keeps it, so the next print would wrap from mid-line). Kept by HT, CHT,
  ED 1, EL 1, EL 2, SU, SD, SGR, HTS, TBC, SO, SI, charset designation, DECSC, IL and DL outside the region. DECRC and
  SCORC restore the saved flag (xterm `ResetWrap` call sites, fe8ad11).
- **History.** Rows scroll into history only when the scroll region is the whole screen (inventory decision 9). IND
  and LF at the bottom, SU, and DL at row 0 with full margins feed it; a region with a bottom margin feeds nothing,
  where xterm saves whenever the top margin is row 0 (#252 asks to reconsider).
- `ops::cursor::go_to` places the cursor by row and column (absolute moves, DECALN home, restore): with origin mode
  on, rows are relative to the top margin and clamped to the margins; otherwise they clamp to the screen. Column-only
  moves go through the private `set_col`, which clamps to the last column.
- `Styles` interns each distinct `Style` once. A collection is due when the table passes twice its size at the last
  collection (never below a floor); `ops::sgr::collect_styles` marks the styles of every cell, history row, pen,
  erase style and saved cursor of both screens, and frees the rest for reuse. Any new holder of a `StyleId` outside
  those must join the roots, and an embedder must not keep an id across feeds.
- `TabStops` mirrors xterm's fixed array: column 0 never holds a stop, shrinking forgets nothing, TBC 3 also covers
  columns a later grow adds, and untracked columns get a stop every eighth column.
- `note_control` runs before every control, ESC, CSI other than REP, OSC and DCS and forgets `last_printed`, so REP
  repeats the last graphic character only if nothing but printing came between.
