# witty-vt: storage

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Storage: scrollback, positions, screens and resize

**A `Position`** is a screen, a logical line number and a content offset in that line. A wide character counts 2 and a
leading spacer 0, so an offset depends on the text and not on the width: reflow re-splits a line without changing any
offset in it, and a position keeps naming its character. Numbers rise down the screen's text, so positions order as it
reads, but they are not consecutive: clients compare them and never count with them. None is given twice. An offset past
`u32::MAX` has no position, which keeps `Position` at 16 bytes.

**Where numbers live.** Every row, live or held, keeps the line and offset it starts at (`Row::start`), 12 of its 48
bytes. So a row takes its number along wherever it moves: into history, inside a scroll region, down from the top. On
the live screen only the first row of a line is read; the rows under it are counted from it by `content_len`, so an
edit at the end of a wrapped row touches no other row. A row entering history has its start set for good, and a held
row is found by a binary search over the rows. Numbers continue through eviction, clearing and RIS, so a position from
before a reset names nothing after it.

**How lines are numbered** (`grid/numbers.rs`). A line can open between two others (RI, IL, a linefeed in a region, a
wrap that ends), so numbers have gaps. Lines opening at the bottom are 2^28 apart; one opening above another takes a
number in the gap before that line. `LineNumbers` notes which numbers of a gap were used by lines now gone, so none is
given again. When a gap is full, or the notes on it were dropped (it keeps 1,024), every line from there down is
numbered anew past all others: positions held on them then name nothing, never other text. After 2^36 lines the grid
numbers all its lines again from the start.

**What may change meaning.** History positions never change; text that was evicted, cleared or scrolled out of a region
has no location. What a program changes in place on the live screen can move a position in it: a soft wrap joins the
row below to its line, and a line cut in two (an erase that ends its wrap, a row opening inside it) keeps its number
for the first part, so a position in the second part goes to the end of the first. A line whose first rows scrolled out
of a region keeps its number and offsets. The alternate screen keeps no scrollback: entering 1049, leaving 1047 and ED
2 retire its numbers. Its rows are cut, not reflowed, so a new width moves the offsets after a wrapped row.

**Wrap flags and row moves.** A grid row move (RI, SD, IL, DL, SU, or a linefeed inside a region) clears the soft-wrap
flag of a row whose continuation moved away: on a live row, and on the newest history row when a region at the top
scrolls without reaching history (`Grid::cut_above`). Autowrap at the bottom margin still pairs its
rows (`Grid::scroll_up_continuing`), and a row that enters history keeps its flag.

**Region scrolls and scrollback.** Only a scroll of the whole screen sends rows to history. Output scrolled inside a
region smaller than the screen never reaches scrollback; programs that pin a status row lose that text. DL on row 0
with margins on the whole screen shifts the whole screen, so the deleted rows enter history, as in xterm (`DeleteLine`
saves them when the cursor is on row 0 of the main screen); below row 0, or on row 0 of a region that ends above the
last row, they do not.

**The viewport** is anchored to the text at its top row, not to an offset, so it stays put as output arrives. If that
text is evicted it pins to the oldest row. It returns to the bottom on a screen switch and on ED 3; snapping on output
is host policy. It keeps the offset it last found for that text until the history changes (`History::version`); every
`Terminal` path that can change the history (a feed, a resize, a damage report) and a scroll find it again, so reading
the view's rows locates the text once per change, not once per row.

**Screen switches.** The target screen takes the cursor (with pending wrap and pen), margins, tab stops and charsets of
the screen being left; each screen keeps its own saved cursor and kitty stack, and every target row is damaged.
Clearing follows xterm per mode: 47 never, 1047 on exit, 1049 on entry. 1049 saves the cursor into the same
per-screen slot as DECSC (xterm's `sc[whichBuf]`), not a slot of its own. ED 2 pushes rows up to the last non-blank one
into scrollback and leaves the cursor where it is; ED 3 clears it. Deliberate: pushing on ED 2 is an owner ruling
against xterm's default (`cdXtraScroll` off); trailing blank rows stay out, and the cursor does not move (VT510 and
xterm; Ghostty homes it).

**Resize** takes columns first, then rows, on both screens. The primary screen reflows; the alternate one truncates.
Shrinking rows first drops blank rows below the cursor, then pushes top rows into history while the cursor keeps its
row, and drops rows below the cursor that hold text only once the cursor is on the top row. Deliberate: xterm (and
Konsole, alacritty) push only the rows that keep the cursor on screen and drop every row below it, which loses a right
prompt, a completion menu, fzf `--height` or a progress display below the cursor for good, and a drag through smaller
sizes compounds it; Ghostty, kitty, WezTerm and foot keep that text, column reflow already did, and no terminfo
capability covers it (principle 3). The alternate screen has no history, so the top rows it would push are dropped.

Growing pulls rows back from history. A resize that narrows the columns and adds rows keeps the text, above and below
the cursor, that the new rows have room for, before it pulls rows back. A saved cursor moves with its rows. Margins
reset, tab stops follow the width, DECOM resets.

The primary screen's saved cursor reflows with its text, by the rule of the live cursor: it goes where the next
character would print. One past the last column is a pending wrap, and further right is the last column with no wrap
pending, so a saved cursor equal to the live one stays equal. Its row is settled once both the columns and the rows have
changed, so it follows text that the new rows have room for. A saved cursor whose text is then in scrollback goes to the
first row, and one whose text was dropped below the screen to the last row; both keep the column the reflow gave. On a
blank row below both the text and the live cursor it keeps its distance from the last row above it that counts as text,
down to the last row of the screen. A saved cursor never changes where text goes: a forgotten `ESC 7` must not push text
into scrollback. After each resize it is a place on the screen and nothing more, so one put on the first row stays with
that row's text, even if a later resize brings its own text back. The alternate screen's saved cursor keeps its row,
moved by the rows a row change moves, and its column is cut to the new width.

**Reflow** (`grid/reflow`): locate the cursor and the saved cursor by line and offset; take the held rows and the used
screen rows; re-split each soft-wrapped line with `Rewrapper`, carrying a row's shell marks and exit status to the row
that receives its first cell and its failed-command flag to every row that receives any of it; rebuild `History` from the rows above the screen; relocate the cursor and the saved cursor
by their offsets (one past the last column is a pending wrap, beyond it clamps). Only the live cursor decides which rows
are used and where the screen starts. Placement keeps the old screen-top text on screen with the rest of its line, so
history rows joined to that line can move onto the screen; scrollback is not otherwise pulled down. In one column a wide
character becomes two blanks, so no later offset shifts. A line that is one row, does not wrap and has no text at or
past the new width is moved, not rewritten: the row is cut or padded to the width and loses its tab-start bits, which
gives exactly the row a rewrite would (each wide character must be its head and the spacer the rewrite writes; any other
row is rewritten). Tests compare every reflow with the full rewrap (`a_skipping_reflow_equals_the_full_rewrap` and each
resize of the seeded random test).

Every output row that receives text from a flagged row inherits its flag, including every part of a split row.
Joining rows combines their flags. A blank row keeps its flag while it survives. Trailing blanks still give way to
text when the screen narrows.

**The cap after a reflow.** A transient narrowing (a tiling split, a window snap) must not lose history for good, so
the rebuilt history keeps every row the reflow produced, up to `History::REFLOW_CAP_MULTIPLE` (4) times its cap; past
that, the oldest go. A push into a history at or over its cap evicts one row, so the excess neither grows nor is
trimmed, and widening back restores all text not evicted meanwhile.
A state round trip keeps the newest cap rows: the writer writes only those, all that a receiver held to its cap keeps.
The ring gives the extra room back once fewer rows need it, and over the cap it has room for exactly the rows held, so
it does not grow. A held row costs 48 bytes beyond its cells (its slot; measured), plus the allocator's overhead on its
own cell buffer: with glibc up to 16 bytes (24 for rows of 3 columns or fewer), an estimate no test measures. So four
caps of the largest `scrollback_lines` hold about 64 bytes a row, 244.1 MiB of headers, and with rows of 3 columns or
fewer up to 72 bytes a row, 274.7 MiB, past 256 MiB. The multiple stays 4 while four caps of the largest
`scrollback_lines` at 48 bytes a row (the allocator's share left out) fit in 256 MiB; past that it becomes 2
(`a_held_row_costs_the_bytes_the_multiple_assumes`). Tests: `a_push_while_over_the_cap_evicts_one_row`,
`a_reflow_keeps_at_most_four_caps`, `narrowing_then_widening_a_full_history_loses_nothing`, and for the round trip
`a_history_over_its_cap_round_trips_as_its_newest_cap_rows`.

**`GridCursor`.** `grid` cannot name `state`, so the cursor crosses the boundary as a `GridCursor` (row, column, pending
wrap) that `Cursor::grid_cursor` builds and `Cursor::follow_grid` unpacks. During a resize the saved cursor is a
`SavedPlace`, whose row may be off the screen (negative in history); `SavedPlace::on_screen` clamps it into a
`GridCursor` at the end.

## Terminal palette

The initial appearance without a host palette is dark. The host palette and current
appearance belong to the terminal. Changing screens keeps them. The terminal stores up to
256 indexed overrides and one each for the default text, background and cursor. Cells keep
palette indices, so replacing a color needs a full repaint and no edits to stored text.
See [Color operations](operations.md#color-operations) for queries and resets.
