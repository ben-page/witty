# witty-vt: the parser

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Parser

The table follows Paul Williams' DEC parser (`vt100.net/emu/dec_ansi_parser`). It departs from it in these places:

- **BEL ends an OSC**, as well as ST, because shells and programs terminate OSC strings with BEL.
- **`:` makes sub-parameters** (`38:2::255:0:0`, kitty and curly underlines) instead of sending the sequence to
  `csi_ignore`.
- **Bytes `0x80`-`0x9F` are decoded as UTF-8**, not run as C1 controls: the stream is UTF-8, where they are
  continuation bytes.
- **ESC inside an OSC or DCS string** goes through `OscEsc` or `DcsEsc`. A following `\` is an ST; any other byte
  abandons the string and is read again in `Escape`.
- **A byte at or above `0x80` in `Escape`** abandons the sequence: nothing is dispatched, the parser returns to
  Ground and decodes the byte as text, so `ESC é abc` prints `é` and `abc`. The Williams table runs `0x80`-`0x9F`
  as C1 controls, which cancel the sequence, and reads `0xA0`-`0xFF` as their GL counterparts `0x20`-`0x7F`, so the
  lead byte of `é` (`0xC3`) would itself end the sequence as the final `C`.
- **C0 controls run in the DCS header states** (`DcsEntry`, `DcsParam`, `DcsIntermediate`), as in the CSI header
  states; the Williams table ignores them there.
- **A byte at or above `0x80` in `EscapeIntermediate` or a CSI header** (`CsiEntry`, `CsiParam`,
  `CsiIntermediate`, `CsiIgnore`) abandons the sequence as in `Escape`: nothing is dispatched and the byte is decoded
  as text, so `ESC [ 1 é m` prints `é` and `m`. The Williams table reads such bytes as in `Escape` (C1 controls
  cancel, `0xA0`-`0xFF` as GL; xterm also reads U+00A0-U+00FF as GL), but in a UTF-8 stream such a byte starts or
  continues a character; xterm, which decodes first, abandons the sequence on a character above U+00FF and drops it.
- **A byte at or above `0x80` in a DCS header** (`DcsEntry`, `DcsParam`, `DcsIntermediate`) sends the string to
  `DcsIgnore`: nothing is hooked and the string is consumed to its ST (or CAN, SUB, or an ESC that does not start an
  ST). A DCS ends at ST, not at its final byte, so decoding the rest as text would print its data (sixel, tmux); xterm
  likewise reads the header as part of the string and keeps it to ST.
- **A third intermediate** makes the sequence ignored: `Intermediates` keeps two; once a third arrives the final
  byte dispatches nothing for ESC and CSI, and a DCS goes to `dcs_ignore`.
- **BEL inside DCS passthrough** is both put and executed, as in xterm: the consumer sees the byte and the bell
  rings. This is a special case in the `Put` arm (`parser/mod.rs`), not a table entry: it is one byte in
  one state, and a special case keeps `Put` a single action.

**Bounds.** CSI parameters keep 32 values, sub-parameters included, and drop the rest whole; values saturate at
65,535 (xterm keeps 30 and folds later digits into the last, a defect: principle 3). An OSC normally keeps 1 MiB.
OSC 52 with the regular clipboard selector (`c` or empty) also allows for base64 overhead and the header,
so 1 MiB of decoded text fits. Overlong titles dispatch truncated. Overlong OSC 8 closes the current link.
An inline OSC 1337 File can carry up to 16 MiB
of source data encoded as base64 plus 4 KiB of metadata. Multipart pieces keep the ordinary OSC cap.
Kitty APC G accepts chunks of up to 8,192 printable bytes including up to 4,096 base64 bytes. A
canceled chunk drops the pending transfer. A sixel DCS retains up to 16 MiB through ST. During
server upgrade the new parser consumes incomplete image strings to their terminator. A cell holds at most 32 zero-width marks. Titles are
truncated to 1,024 bytes at a char boundary, never dropped (xterm drops titles over 1,000 bytes). The title stack holds
10, the kitty flag stack 8 beyond the current flags.

The dispatcher keeps at most 512 printable ASCII bytes for an enabled DECRQSS or XTGETTCAP request. A control
delivered as data or a byte beyond the cap invalidates the whole payload. CAN, SUB or an interrupted ST cancels
the request. XTGETTCAP accepts up to 32 nonempty, even-length hex names in one request and limits its single
reply to 4 KiB. No DCS query issues a reply before ST.

Rejected: reusing `vte`. It would leave what bytes mean to alacritty's project, and the bulk print path and the C1,
DCS and string-limit rules need control of the parser.
