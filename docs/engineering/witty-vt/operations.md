# witty-vt: operations

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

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

### Grapheme clusters and margins

Mode 2027 opts into extended grapheme clusters. Witty checks the preceding cell and its
stored scalars with the new character across feed boundaries. It uses the locked Unicode 17
segmenter with the Unicode 18 width table. Newly assigned sequences may split differently.
The [grapheme_clustering preference](../../user/settings.md#top-level) sets the mode at startup
and on a full reset. Programs can override it with DECSET and DECRST.
Legacy width remains the default, with flags [drawn over two cells](#flags-in-legacy-widths).
With the mode on, a selector or second regional indicator can promote a narrow cell to wide
and wrap it at the right edge. The engine keeps at most 32 additional scalars in a cell.
The wire carries up to 16. Copy reads the engine's text.

Mode 69 (DECLRMM) enables DECSLRM (`CSI left ; right s`). With mode 69 off, `CSI s`
saves the cursor. Origin mode makes the top left of the rectangle the origin. Backward
and forward index (`ESC 6` and `ESC 9`) shift the region at its edges. Scrolling a
partial-width rectangle leaves the side columns in place and adds no scrollback.
Resize resets the margins. The state writer restores margins on handoff.

### Flags in legacy widths

`wcwidth` counts a flag's two regional indicators as one cell each, so one flag fits their two cells
with no change of width. The engine and the wire keep the two cells. Cursor reports, copy, selection and
overwrites see each indicator. Only `witty-render` joins them (`flag.rs`), so a program needs no mode 2027.

- Indicators pair from the start of their run (UAX #29, GB12 and GB13). An odd one out stays a letter.
  Pairing reads the cells as they are now, so it does not matter whether the two came in one write.
- A run that wraps keeps its pairs. A pair the wrap splits shows as two letters, one on each row, and the
  next row pairs from the indicator after it. At a hard line break pairing starts again.
- When a run began above the top of the viewport, its indicators there show as letters until the run ends.
  A guess could show another country's flag.
- A pair the emoji font lacks shows as two letters. Noto Color Emoji's `?` flag for unknown pairs counts
  as lacking.

Other sequences, such as skin tones and families, need fewer cells than their `wcwidth` sum, so they still
need mode 2027.

## Modes, replies, events and synchronized updates

Case rulings: `tools/vt-diff/corpus/03-*.toml`.

- **Replies** go through `Ctx::reply`, which applies `Config::replies`. The kitty keyboard query lives in
  `ops::keyboard`, XTGETTCAP in `ops::termcap` and other device and mode queries in `ops::reply`.
- **Cursor position.** DECXCPR uses DSR 6's policy and coordinates and includes page 1. The inventory selects the
  three-field response that xterm uses for a VT330 or VT420 even though Witty's primary attributes say VT220.
- **Mode reports.** XTQMODKEYS answers resource 4 with the live `modifyOtherKeys` setting. DECRQSS reports SGR
  without a hyperlink, cursor shape and blink (0 for the host's shape), vertical and horizontal margins, rows (`*|`) and
  `>4m`. Unimplemented selectors get a negative reply. SGR and cursor codes share the state writer's encoders.
- **Opt-in identity and capability reports.** XTVERSION identifies Witty with the configured package version.
  XTGETTCAP reports `TN`/`name` as the child's `TERM`, `Co`/`colors` as 256 and `RGB` as 8. It uses the live
  key encoder for arrows, Home, End, Page Up and Down, Insert, Delete, Backspace and function keys. Each response
  ends at the first unknown name, which is echoed in hex without a value. The success flag describes the first
  name, as in xterm. A malformed request yields a negative reply with no reflected bytes. These two reply kinds
  are off in `V1_DEFAULT`. Witty enables both in the adapter. Conformance cases enable them with `config.replies_on` and use a fixed sample version.
- **In-band size reports.** Mode 2048 ([specification](https://gist.github.com/rockorager/e695fb2924d36b2bcf1fff4a3704bd83))
  sends `CSI 48 ; rows ; cols ; height ; width t`, with zero pixels while no window has measured a cell. Every enable
  reports at once, in byte order with other replies. A change of the cells or of their pixels then owes one report of
  the latest size, which the host takes with `Terminal::take_size_report`. Going back to the old size still owes one,
  since the resizes may have moved or cut text. The `TextAreaSize` reply policy covers it.
- **OSC payloads** sent to the host for validation include raw clipboard data and notification fields.
  The engine handles progress, cursor shape, [colors](#color-operations) and the bounded title stack
  (`MAX_TITLE_BYTES`, `TITLE_STACK_DEPTH`).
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
  defaults on, as Witty users relied on with both earlier engines, and RIS keeps it (principle 3; xterm's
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
  columns a later grow adds, and untracked columns ordinarily get a stop every eighth column. DECST8C (5, zero
  or omitted) clears every stop, then sets stops at columns 9, 17 and so on within the current width. A later
  grow adds no stops beyond that width (xterm-snapshots fe8ad11, `CASE_DECST8C`).
- `note_control` runs before every control, ESC, CSI other than REP, OSC and DCS and forgets `last_printed`, so REP
  repeats the last graphic character only if nothing but printing came between.

## Color operations

The host supplies the current profile palette with `Terminal::set_colors`. See [Terminal palette](storage.md#terminal-palette) for the initial state.
CSI ? 996 n requests the light or dark preference. A subscriber (mode 2031) also gets a
report when that preference changes. Status reply policy controls both reports and color queries.

OSC 4, 10, 11 and 12 accept hexadecimal #RGB through #RRRRGGGGBBBB and rgb:r/g/b with
one to four hexadecimal digits per channel. A single OSC 4 processes up to 256 pairs,
even if a query repeats the same index. OSC 104 clears specific indexed overrides, or all
of them without parameters. OSC 110–112 reset the foreground, background and cursor
respectively. Resets reveal the latest host palette. Both screens share the overrides.
The state writer preserves overrides and subscriptions on handoff. RIS clears them.

Mode 5 exchanges the default foreground and background, ANSI black and white and their
bright counterparts when drawing. Indexed and explicit RGB values in cells stay intact.
The renderer resolves SGR 58 independently of the text foreground for each of the five
underline styles. Hover and armed link colors still take precedence.
