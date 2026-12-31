# witty-vt: architecture

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Layers

```
parser -> dispatch -> ops -> state -> grid        leaves: config, encode, event, width, flags
                      input, query, state_vt: beside ops, read only
terminal: the public facade over all of it
```

Each layer uses only the layers to its right.

- `grid` is storage: cells, styles, rows, scrollback, damage, and the primitives that keep their invariants (a wide
  character is two cells, a row's zero-width marks stay with their cells). It names nothing from `state`, `ops`,
  `dispatch` or `parser`, so it can be tested and reasoned about alone.
- `state` is what the terminal remembers: `State` holds the screens, modes, styles and one small struct per feature.
  It names nothing from `ops`.
- `ops` is behavior, one module per family (cursor, erase, edit, print, replies, ...). An operation takes a `Ctx`
  (the state, the event sink and the time of the feed) and typed arguments, and changes state through the primitives
  below it. No operation names the parser.
- `dispatch` routes the parser's actions to named operations through tables (C0, ESC, CSI, OSC, DCS, modes) and
  decodes their arguments; it does no work of a sequence and frames a few payloads. `Sequence` and `Params` stay in
  `parser` and `dispatch`. Dispatch decodes:
  - counts (CUU, CUD, CUF, CUB, CNL, CPL, VPR, HPR, CHT, CBT, SU, SD, ICH, DCH, IL, DL, ECH, REP and the kitty pop):
    a `NonZeroU16`, so 0 or missing is 1 and no op sees 0; the op applies any clamp to the screen or line;
  - positions (CHA, HPA, VPA, CUP, HVP, DECSTBM): 1-based parameters, 0 or missing 1, passed 0-based; DECSTBM's
    bottom is `None` when missing or 0, and the op reads `None` or a row past the screen as the last row;
  - selectors, as the op they pick: `CSI J`, `CSI K`, `CSI g`, `CSI n` (5 and 6), `CSI t` (18, and 22 and 23 with
    their title selector, a `TitleParts`), DA1 and DA2 (only `Ps` 0), `CSI s` and `CSI u` (only without
    parameters), DECSCUSR (a `CursorStyle`), XTMODKEYS (a `ModifyOtherKeys` level) and the kitty set mode (a
    `KittySetMode`);
  - values: the DECRQM mode number and the kitty flags (`KittyFlags`, a value past 255 read as 255);
  - SGR (`dispatch/sgr.rs`): the parameter groups, each a parameter and its sub-parameters, as a lazy iterator of
    `SgrChange`s, the pen changes they name (a reset, attributes on or off, an underline, a blink or a color); no
    groups are one reset, a group that names no change yields none, and an invalid color still consumes its groups. A
    color written with `;` that omits a component is invalid (`48;2;;;`), as in xterm; as a sub-parameter an omitted
    component is 0. `ops::sgr` applies the changes;
  - the modes: a mode without a hook has its flag stored by dispatch; a mode with a hook leaves its flag to the
    hook, which may decline to store it (DECCOLM).
- `parser` turns bytes into actions with a table-driven state machine and decodes UTF-8. It knows no terminal state.
- `state_vt` is the state writer. It reads `state` and `grid` and the parser's place (`Parser::pending_bytes`) and
  changes nothing.
- The leaves have no dependencies on the layers: `config` and `event` are the embedder's vocabulary, `width` pins the
  Unicode width table, `flags` is the bit-set macro, `encode` holds the VT byte writers (`ESC`, `push_csi`,
  `push_decimal`) that the parser, `input` and `state_vt` share.

## A feed

`Terminal::feed` builds a `Ctx` and a `Dispatcher` and runs the parser over the bytes. The parser calls the
dispatcher (print, execute, ESC, CSI, OSC, DCS); the dispatcher matches the routing table and calls one `ops`
function; that function changes `State` and may call `Ctx::emit` or `Ctx::reply`. Both go straight to the `Sink`, so
replies and events arrive in the byte order of what caused them; `Ctx::reply` first checks `Config::replies`. A DCS
in progress is kept in `Hooked` on the `Terminal`, and the parser keeps its own place, so a feed may end anywhere.
Every operation that changes what a row shows marks it in the grid's `Damage`; setting the tab-start bit is the one row
change that does not, because the bit is invisible.

## How the host reads

After a feed the host calls `take_damage` for the changed rows and whether the cursor or a mode changed, then reads
rows through `grid()` or `viewport_row()`, the cursor through `cursor()`, the modes through `modes()`. `Position` names
text so it survives scrolling; `text`, `search`, `span`, `prompt` and `command_output` are bounded read-only queries
over the screens. Input goes the other way: `encode_key`, `encode_paste`, `encode_paste_raw`, `encode_focus`,
`encode_mouse` and `encode_text` append to a buffer and never change state.

## Why it is shaped this way

- **`grid` takes no `State` or `Ctx`.** A primitive that needs the pen or the margins takes them as arguments, so the
  invariants of storage cannot depend on terminal behavior.
- **`State` and `Screen` are aggregates of types owned by one module each** (`Modes`, `TabStops`, `Charsets`,
  `KittyStack`, `TitleState`, `SyncState`, `Viewport`), and each type keeps its own invariants behind private fields
  and methods (`KittyStack::push` and `pop`, `TitleState::push`). A change adds fields to its own type and never edits
  the aggregate; `State::new` builds each part with `default()`. `State::reset` and `Screen::reset` destructure every
  field, so a field added to either does not compile until its reset says what RIS does with it.
- **`input` and `query` take the narrowest state they need** (`&Modes`, `KittyFlags`, `&Screens`), not `State`, so they
  cannot change anything and are tested without a terminal.
- **`Cursor` keeps its rules behind private fields**: the moves (`move_to`, `move_to_row`, `move_to_col`) clear a
  pending wrap and a tab (`tab_to`) keeps it; printing (`advance`) makes a wrap pending when it passes the last
  column, and no move does; the pen and erase style change together (`set_pens`). The methods that put back a saved
  place or follow a resize carry the pending wrap with the place: `restore_wrap_and_pens` takes the saved one, and
  `follow_grid` the one the grid's resize gave. The cursor does not know the screen's size, so callers clamp the place
  they give it (`ops::cursor::go_to`, `SavedPlace::on_screen`).
- **The public API is one curated list** in `lib.rs`; everything else is `pub(crate)` or private.

## Invariants

These hold on both screens after every feed and resize, and on the active screen's viewport after every viewport
scroll. The engine indexes cells and rows directly, so its freedom from panics rests on them. One function checks
them all: `check_invariants` in `terminal/random.rs`, which calls the grid's own check in `grid/testing.rs`. The
seeded random test runs it after every step of generated bytes and resizes.

- The grid is the terminal's size: as many rows as the screen, each with as many cells as it has columns.
- A wide cell is followed by its spacer. A leading spacer sits only in the last column of a row that wraps.
- History holds no more rows than four times its cap (what a reflow may keep: [storage](storage.md), The cap after a
  reflow). Each held row starts where the one before it ended, the start kept beside it is its line's rows before it
  summed, and the live screen starts where history ends.
- The cursor and the saved cursor are inside the screen.
- The margins are in order (the top margin at or above the bottom one) and inside the screen.
- The tab stops cover every column.
- The viewport is no further into history than history holds (the active grid's), and its top text is located
  against the history as it is now: the offset it keeps is the one a fresh lookup finds.
- The last live row of a grid does not wrap: nothing follows it to continue on.
