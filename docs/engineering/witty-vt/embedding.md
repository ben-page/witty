# witty-vt: embedding

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Embedding: witty-term

`witty-term` is the only product crate that names `witty_vt` types; it keeps `TermState`'s public API and the wire
types. The engine takes policy as parameters ([principles](principles.md) § Scope), so everything Witty-specific lives
in the adapter: which identity and reply kinds the engine answers with, which OSC payloads become events, and how rows
reach the wire.

| Module | Responsibility |
|---|---|
| `policy` | `engine_config`: identity (DA1 `62;22`), `V1_DEFAULT` plus Version and Capabilities, the kitty keyboard switch |
| `events` | a `witty_vt::Sink` turning engine events into `TermEvent`s in byte order |
| `marks` | OSC 133/633 raw marks as `ShellMark`s |
| `notify` | OSC 9 and 777 notifications, and OSC 99 chunk assembly |
| `program_status` | OSC 7501 reports and the capability query |
| `decode` | byte decoders shared by the policies |
| `encode` | viewport rows copied under the lock, encoded outside it |
| `modes` | modes and cursor shape between engine and wire |
| `wire` | wire types to engine types and back: keys, positions, spans, search, mouse events |
| `input` | the engine's key, text, paste, focus and mouse encoders behind `TermState` |
| `query` | text, span and search in resumable chunks; each viewport row's position |
| `term` | the `TermState` facade; each method delegates and translates types |

**Event policy.** The shell mark's nonce is read here and checked by the server, not by the adapter. A 7501 report
that breaks a limit, fails to decode or holds a control character is discarded whole. OSC 99 chunks are assembled in
`notify` (at most four pending, ids up to 64 bytes). Witty's caps (title, command line, notification title and body,
mark and URL bytes) apply after the engine's own, so a long title is truncated, not dropped. Progress and icon-name
events have no consumer and are dropped.

**Notification queries.** A [kitty support query](https://sw.kovidgoyal.net/kitty/desktop-notifications/#querying-for-support)
with an empty payload, `p=?` and one identifier of 1 to 64 ASCII letters, digits or `_+-.` gets
a reply in PTY order when status replies are enabled. Witty advertises title, body, all three
urgency levels and the always occasion. The tray treats unfocused and invisible alike. It can
still suppress notifications according to local settings. A query never completes a pending
notification. The reply shares the batch byte limit with other replies.

**Feed and locking.** One `feed` per PTY read, stamped with `Instant::now()`. Viewport rows are copied under the
terminal lock into `RawRows` and encoded outside it, so encoding never blocks the read loop.

**Wide-character cursor.** The engine's cursor column is the raw column. On the second cell of a wide character
`TermState` reports the first cell's column, so the cursor sits on the glyph.

**Kitty keyboard.** On by default; `[keyboard] kitty_protocol` turns it off for terminals started afterwards
(ADR-0025). Off, the engine neither tracks the flags nor answers the kitty query. The client always sends full key
events, so the switch is policy only. The wire `Modes` carry no kitty field.

**Damage.** A cursor- or mode-only change is `DamageKind::Partial` with no rows, so it still reaches clients.

**Bench.** `crates/witty-term/benches/pipeline.rs` measures the bare engine and `TermState` over the same bytes;
rio-vt remains only inside `tools/vt-reference` as a comparison engine.

**Inline images.** The window supplies physical cell dimensions with its resize. The last measured
resize sets the dimensions used by the PTY, CSI 14 t, CSI 16 t, XTSMGRAPHICS and pixel-sized images.
An unmeasured resize preserves that measurement. A fresh terminal with no measurement leaves pixel
queries unanswered. The engine accepts direct Kitty data, sixel and inline OSC 1337. It exposes
immutable, encoded sources and viewport placements through `Terminal::visible_images`. See the
[image decision](../../adr/0067-inline-images.md) for caps and lifecycle.

**In-band size reports.** The PTY reader sends what mode 2048 owes, so a report follows the replies of the batch
before it, and a resize wakes an idle reader. A resize holds the terminal's lock until the PTY has the new size, so the
report never comes first. If the reply queue is full, the report stays owed. After a server upgrade the new server
reads the cell size back from the PTY and sends each subscriber one report, since the old one may have stopped between
a resize and its report.

### Over the wire

**Images on the wire.** A newly visible terminal sends a full `TermUpdate::images` snapshot.
An empty snapshot clears previous images. An absent snapshot means the previous one still applies,
even in a full update of the text. The session compares source generations and placement metadata
after releasing the terminal lock. Each snapshot includes each visible source once.

**Host input is encoded by the server.** The client sends portable key events (`ClientMsg::Key`), committed text with
no key (`Text`), raw paste text (`Paste`), focus changes (`FocusReport`) and mouse events (`Mouse`). The server's
`router/input.rs` encodes each into a fresh buffer and writes it to the PTY, one message at a time, so a program reads
its input whole and in the order the router got it. The client cannot know the modes in force when a key is processed:
its copy is a frame old, and a program that changes a mode and reads a key can race it. The engine is also the one place
that knows kitty, legacy and application-mode encodings. A panic in an encoder kills one terminal, not the router
(`guarded`).

**Input never waits for the terminal's lock.** The router encodes with `SharedTerm::input_modes()`, a copy of the
engine's `InputModes` that every holder of the lock publishes just before letting it go. The re-run and a restored
terminal's held command read bracketed paste from the same copy. Bound: input uses the modes of the last *finished*
read, not of one still being parsed, so a program that turns focus reports on gets them once the read that turned them
on has finished. The copy is published before any window, event or reply can show what a read did, so a key pressed in
answer to anything on screen is never encoded with older modes.

**Positions on the wire.** `Pos { screen, line, offset }` mirrors `witty_vt::Position`: the screen, a logical line
number, and a cell offset within that line. `TermUpdate::row_starts` holds the position of every viewport row's first
cell (`rows` entries), and the client computes a cell's position as its row's start plus its column. That needs
the engine's numbering to count cells within a logical line, not rows; `positions_count_cells_within_a_logical_line`
in `witty-vt` pins it. `TermUpdate::oldest` is the first position the screen still holds, so the client sees eviction.
The starts cost about 4 bytes per viewport row, so an update carries them only when they changed since the session's
last update of the terminal, and with every full update; `None` otherwise, and the client keeps the last set (#468).
Selections are `PosRange`s, so they survive a resize, a reflow and scrolling, which absolute line numbers did not.
When an update brings a new size, the client compares the selected text by position and drops the selection if it
changed or was cut off: a program can redraw in that same update, and a new width on the alternate screen cuts rows,
which moves the positions after a soft-wrapped one.

**Queries.** `SelectRange` (text), `Span` (word or line around a position) and `Search` are requests answered
by the server. The router hands each to the asking window's session thread. Each step takes the terminal's
lock anew, with a budget of `QUERY_BUDGET_ROWS` (512) rows. A text query resumes at the position returned
by `Chunk::More`. A search finishes the logical line it starts, and a line span takes one call.
A word step also checks the glyphs at the unfinished ends and looks one row beyond each side.
The first step bounds the walk by the clicked offset plus the number of cells held then, so new output
cannot keep it going forever. A newer span on the same terminal ends the previous request with `None`.
Between steps the session serves the window's other output. A position the engine
does not know (forged, or evicted) answers empty, `None` or `Gone`; a panicking query still answers exactly once and
stops that terminal.

**Conversions live in `witty-term`.** `wire.rs` is the only place that converts between `witty-protocol` and
`witty-vt` types; `witty-server` and `witty-ui` never name an engine type, and `witty-protocol` has no engine
dependency. The conversions are total: no protocol enum is `#[non_exhaustive]`, so a new variant fails to compile
until `wire.rs` handles it. Two inputs are still refused: a key name outside F1-F35 and a mouse button above 2. The list
of key names in `wire.rs` is the one place to extend when the protocol gains a key.

**The old wire's leftovers.** `Paste` carries raw text the server encodes. `Input`, `SelectText`, `SelectTextAbs`,
`TermUpdate::epoch` and `scrolled` were removed in protocol 24. The `Modes` fields the client no longer reads are
still filled truthfully.
