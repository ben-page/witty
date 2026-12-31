# witty-vt: queries and shell marks

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Queries and shell marks

**`query` is read-only.** It takes `&Screens` and never mutates; `ops` is the only writer. Results name positions on the
active screen only (`position_at` names active points; a point on the other screen could not be converted back), so
other-screen and stale positions are typed errors.

**One definition of a row's text.** `query::lines` (`Lines`, text cells, occupied length) is shared by extraction and
search, so a match is always copyable text: trailing blanks are dropped except where a soft wrap ends a row, a wide
character's spacer maps to its first cell, zero-width marks stay with their character. Extraction alone restores tabs
(search matches the spaces the cells hold): HT sets the tab-start bit on the first cell it crosses when every crossed
cell is blank, any write to that cell clears it, and extraction emits a tab only while the blanks still reach the next
stop. ICH, DCH and insert mode move the bit with its cell, which is safe for that reason; reflow drops it, so text
copied after a resize holds spaces. A stream selection that ends inside a line's text keeps every cell it covers,
blanks included; only the blank tail past the row's text (`occupied_len`) is dropped, and a block drops trailing
blanks.

**Budgets and resume.** `text` and `search` take a work budget and return `More` with where to resume, so a call stays
short on a huge scrollback. Text may split a logical line between rows; search counts whole logical lines, because DFA state cannot live
in a `Position`, so a line is never split and a megabyte line is scanned in one call. `search_range` collects every
match starting between two positions (up to a cap) the same way, tiling each logical line once however many matches
it holds, and resumes at the next line's first cell.

**Search** compiles the pattern to two lazy DFAs (regex-automata `hybrid`), a forward one that finds a match end and a
reverse one that, bounded by the forward start, finds its start. Both are stepped over cells' UTF-8 bytes. Caches are
created per search call, so `Search` is immutable, `Send` and `Sync`. Rejected: caches kept in `Search` behind `&mut`,
which would save re-determinizing states between calls but break the `&Search` contract. Bound: a Unicode word
boundary (`\b`, `\B`) cannot be stepped byte by byte, so such a pattern is refused; `(?-u:\b)` works. Bound: a
pattern whose compiled automaton (either direction) needs more than 10 MiB is refused as `SearchError::Pattern`
("pattern too large") before that memory is used; the largest literal the wire allows (4,096 bytes, case-insensitive)
still compiles. A match never crosses a hard line break and is never
empty.

**Spans** classify cells as blanks, word characters (alphanumerics plus the host's set) or single-character
punctuation classes, and join soft-wrapped rows; a line span is whole rows of the logical line.

**Marks are row metadata.** `ops::marks` sets them before the mark's event (A and N fresh-line first); the grid's row
primitives and reflow move them with their row. Prompt navigation and command output read row metadata only, never
cells. The server uses `Terminal::mark_span` and `walk_marks` to release the terminal lock between row
budgets. A walk stores positions for the next row, initial cursor and bottom row so output cannot extend it
indefinitely. Prompt results name column zero. Previous and next skip the starting row, while command lookup
includes it. Last output starts at the live cursor and steps back one command when the cursor is on a fresh
prompt. A command needs a prompt and a distinct output row. The bounded query declines ambiguous output
sharing the prompt row or having multiple output starts on different rows. A missing command never causes a
search for an older command with output. The caller can discard the walk at any step.

**Failed commands.** A command end arrives on the next prompt's row, so `ops::marks` keeps the running command's place
in `State::command` and flags the command's own rows, from its prompt to the last row before its output, when the end
has a status other than 0 and 130 (an interrupt). `Row::is_failed` reads the flag and `MarkQuery::PreviousFailed` finds
the first row of the nearest flagged command above. The flags move with their rows through scrolling and reflow, and
erasing a whole row clears them. A flag set on a history row counts as a change to the screen, because the viewport may
show that row.

A mark with more than 16 `;`-separated fields is no mark: nothing is recorded and no event is sent, as for an OSC
cut at the size cap. The fields are counted before any is copied.

**Text from elsewhere.** The host calls `set_elsewhere` before feeding output from another machine or a container.
Printing then flags each row written. `elsewhere_at` reads the physical row holding a position, so the host can
suppress local file links there even after the program exits. `elsewhere_in` checks every row of a bounded link
range, including the middle of a wrapped path. A local write or partial erase keeps the flag. Erasing
the entire row or resetting it for reuse clears it. RIS clears the rows and keeps the host's answer for new text.

**Rulings.** Each is a corpus case in `tools/vt-diff/corpus/06-*.toml`. Both search directions use one match set
(leftmost-first, non-overlapping, from the line start) and exclude `from` (a `from` past its row's last cell excludes
nothing there, and `SearchFrom::Edge` starts outside the text), so next and previous step past the current
match. There is no wrap-around at either end (host policy). Block text is one line per row: it does not join soft
wraps, drops every row's trailing blanks (a soft wrap keeps none, as its row is a line of its own), and includes a wide
character cut by either edge. `133;A` and `133;N` start a fresh line before marking; `633;A` does not; `133;L` and
`133;I` change no row.
