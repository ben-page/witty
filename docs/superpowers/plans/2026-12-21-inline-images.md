# Display images transmitted by terminal programs

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

#56 covers kitty graphics, sixel and iTerm2 OSC 1337. A local path must never be required for an image
sent over a PTY. Deliver a static image from program output through to pixels early, then expand coverage.

## 1. Establish the contract

- [x] Check the [inventory](../../engineering/vt-inventory.md), [engine architecture](../../engineering/witty-vt.md),
      ADR-0020, ADR-0055 and ADR-0060. Read the protocol owners' current specifications and check actual
      agent or helper output. Record the version, query, payload, placement, cursor and expected reply
      for a minimal example of each protocol. Write synthetic fixtures. Use the corpus process for
      byte-level rulings. Keep unsupported operations explicit in the matrix.
- [x] Review the expensive choices with the owner before committing to an API. Compare host workers
      decoding once per terminal with per-window decoding of bounded source data. The former shares
      results but expands wire traffic and exposes the server to decoders. The latter repeats work
      and must keep dimensions, cursor movement and replies deterministic even while detached.
      Prefer window decoding where geometry can be validated independently. Resolve asynchronous
      errors, decoder dependencies, memory ceilings and the upgrade policy in the design review.
      Keep I/O and threads out of `witty-vt` and decoding off the PTY and render loops.
- [x] Recommend direct data first. Decide explicitly how to reply to file, shared memory, transfer
      and animation requests. Printed bytes alone must never authorize access to host files, saving a
      download or fetching a URL. Document omissions against #56 instead of claiming full support.

## 2. Establish geometry and placement

- [x] Trace cell and drawable pixel dimensions from a window to the PTY and query replies. Resolve
      which window supplies dimensions on a second view, detached terminal, DPI change or Overview
      resize. Cover CSI 14 t, CSI 16 t and XTSMGRAPHICS. Start with `replies_respect_the_reply_policy`
      in `witty-vt/tests/sequences/replies.rs` and `a_preview_resize_of_a_shown_terminal_applies`
      in `witty-server/tests/overview.rs`. Preserve reply ordering with adjacent queries.
- [x] Model separate image data and placements, scoped to a terminal and screen. Exercise reuse,
      replacement, partial overlap, erasure, overwrite, deletion and clipping. Verify scrolling,
      reflow, history eviction, resets and alternate screens against `links_survive_reflow`,
      `erased_scrollback_positions_are_gone_and_never_reused` and `alternate_positions_end_with_their_session`
      in `witty-vt/tests`. Account for live row renumbering (#314). Check stale decode completions
      after an ID is reused. Release data when references and outstanding work end.

## 3. Take one kitty image through the full path

- [x] Begin with a tiny direct pixel payload and a query. Check APC recognition beside
      `apc_pm_sos_are_consumed_to_st` in `witty-vt/src/parser/tests.rs`. Feed every split point,
      cancellation and an unknown APC followed by printable text. Bound declared and actual lengths,
      pending chunks, dimensions, total pixels, decompression and outstanding work independently.
- [x] Send the placement and bounded image content via `witty-term` and `witty-protocol`. Test
      malformed lengths before allocating, coalesced updates, a client missing an earlier image,
      a slow reader and a second window. Use `server_messages_are_pinned` in `witty-protocol/tests/golden.rs`,
      `detach_and_reattach_keeps_terminals_running` in `witty-server/tests/session.rs` and
      `preview_streams_screen_and_typing_reaches_it` in `overview.rs`. A reconnect reconstructs the
      visible screen without repeating old replies. Avoid retransmitting the payload on each text edit.
- [x] Render through `witty-render`. Use `renders_grid_offscreen` and
      `a_view_the_frame_did_not_prepare_gives_its_buffer_back` in `tests/gpu_smoke.rs` for known pixels,
      clipping to a pane, ordering with text and selection, alpha, scaling, eviction and GPU limits.
      Count encoded and decoded data, pending messages and textures against explicit budgets. Verify
      a flood cannot stall typing elsewhere. Enable capability answers only for working paths.

## 4. Complete each protocol independently

- [x] Kitty — add chunking, compression, encoded and raw formats, query, transmit, display, put and
      delete, placement keys, quiet/error replies and Unicode placeholders. Interleave two IDs and
      test a missing final chunk, reset mid-stream, an over-budget replacement and a malformed query.
- [x] Sixel — start from `dcs_hook_put_unhook` and `esc_inside_dcs_aborts_it_unless_it_is_an_st`
      in the parser tests. Cover raster attributes, repeat counts, palettes, background, cursor,
      margins and scrolling, including modes 80, 1070 and 8452. Keep unrelated DCS processing intact.
      Verify DA1's sixel bit with `da1_reply_uses_the_identity` only once display works.
- [x] iTerm2 — cover inline File and multipart framing, aspect ratio, units, malformed base64,
      conflicting sizes, missing parts and cancellation. Check BEL and ST, the ordinary OSC limit
      (`osc_over_the_cap_is_truncated_and_flagged`), and adjacent title reports. Avoid expanding the
      general OSC buffer to accommodate image payloads.

## 5. Verify across lifecycle boundaries

- [x] Compare uninterrupted output with a handoff during a sequence and after placement using
      `an_unfinished_sequence_finishes_the_same` in `witty-vt/src/state_vt/tests/parser.rs` and
      `step_1_restores_the_layout_with_screens_and_keeps_ids` in `witty-server/tests/upgrade_new.rs`.
      Check the agreed fallback, no leaked payload text and no stale image after a fresh-shell restore.
- [x] Run the affected crate tests and corpus, then inspect each protocol in an isolated window,
      including a resize, scrollback and reattach. Record actual agent and helper results separately.
      Publish the supported subset, limitations and resource policy. Reconcile #56 before retirement.

## Execution record for #56

- The engine answers CSI 14 t and CSI 16 t under the existing text area reply policy when the host
  supplies nonzero cell dimensions. The text area follows grid resizes. Without a measurement
  the engine stays silent. The last measured resize wins, including an eligible Overview
  resize. Unmeasured resizes preserve the last measurement. The PTY gets zero pixel fields
  on overflow. XTSMGRAPHICS reads the measured grid clipped to the 4,096-pixel maximum.
  The [image ADR](../../adr/0067-inline-images.md) records owner decisions about static direct
  images, budgets, upgrades, decoder isolation and unsupported operations.
- The parser recognizes APC G with at most 8,192 printable bytes per chunk, including controls
  and data. It reuses idle string storage. A malformed or oversized chunk is discarded as a
  whole. This provisional framing limit leaves room for a 4,096-byte payload and its header
  and can reject longer extension headers. Canceled or malformed chunks drop the pending
  transfer. A server upgrade drains an in-progress image to its terminator. A reconnect to the
  same server receives the entire visible snapshot without a second acknowledgement.
- The first parser checks exposed joined fragments and a pending escape lost on handoff.
  After the fixes, `cargo test --locked -p witty-vt -p vt-diff` passed 1,043 with 0 failures.
  The corpus includes a 10 by 3 grid with 9 by 17 pixel cells, reporting 51 by 90 for the
  area and 17 by 9 for a cell in height-first order. This verifies engine behavior only.

### Checks and rulings for owner review

- Geometry tests initially exposed an absent API, zero dimensions accepted on the wire and
  missing measurements in the terminal. Focused checks passed for the PTY ioctl, PTY resize,
  two Overview server cases and 87 window resize and Overview cases.
- The initial adapter query was silent. Four direct Kitty engine cases passed after dispatch,
  including every split, put, delete, replacement, quiet errors, scrolling, reset and upgrade.
  Kitty accepts base64 direct transport only. A successful status reply acknowledges validation
  and storage or a query. An unsupported transfer with an image ID receives an error subject to
  quiet mode. Neither a filename nor a shared-memory name is resolved.
- The first sixel and graphics-geometry tests produced neither a placement nor a response.
  An upgrade resumed a pending Kitty image and acknowledged it. Two state-writer comparisons
  also exposed the new drain state. With those fixes, 496 library and seven graphics tests
  passed. Two further red cases now pass for cancellation between chunks and alternate-screen
  erasure. The separate iTerm2 suite covers nine cases.
- Protocol goldens caught the added presence byte and explicit destination size. A malformed
  PNG header with mismatched dimensions exposed a missing cross-check. A server test first
  failed at the absent placement. It now covers two windows, split writes, changed content,
  an unchanged text update, a reconnect and an explicit clear.
- The conformance rulings add a Kitty direct query answered before DA1 and a sixel geometry
  read returning width before height. Status replies govern Kitty, text-area replies govern
  XTSMGRAPHICS, and unsupported writes cannot raise the raster limits.

- After isolated display checks for all three formats, DA1 now reports `CSI ? 62 ; 4 ; 22 c`.
  The extra two bytes exposed fixed reply-budget assumptions in the tests. A 16 KiB batch now
  carries 1,489 complete DA1 replies. The configurable identity remains authoritative.
  After the changes, 1,121 tests passed across the five libraries, sequences, images,
  conformance and source verification. The independent `scripts/check-vt-reference.sh` passed.
  Alacritty ignores the Kitty query and returns DA1 alone. Rio acknowledges the image and
  reports additional DA1 features. Both differences are recorded in the reference list.
- A real scripted server delivered the same red pixel to the first view, an Overview preview
  and a new connection. Only the first delivery acknowledged it. Both Overview checks passed.
  Oversized APC, DCS and OSC bodies drained through ST, preserving the next printable bytes.
- The [Kitty specification](https://sw.kovidgoyal.net/kitty/graphics-protocol/) requires
  finishing one image before starting another. A new transfer supersedes an unfinished one.
  Continuations cannot join two IDs. The tests also exercise two completed IDs, U+10EEEE,
  placement selection via underline color, missing column marks, overwrite and deletion.

### Window verification

- Missing decode, texture and snapshot APIs failed the first checks. The first Overview test timed
  out without a texture. A native 1 by 6 raster then stretched to a whole cell and an opaque sixel
  left its background transparent. After fixing those paths 14 window tests and 3 image geometry
  tests passed. A separate foreground test first found unwanted marks on a placeholder. It passed
  after the renderer kept only that cell's background.
- Sharing a sixel color initially produced the default register value in the next image. A shared
  palette now takes effect only after a successful transfer. Its register definitions travel with
  later images. A direct rerun passed 15 image cases, 9 iTerm2 cases and 2 palette cases.
- A synthetic profile in an isolated X11 window sent red and green Kitty pixels, a native blue
  ImageMagick sixel and a yellow iTerm2 PNG. A premature capture showed the connection banner.
  With the client connected, each color appeared in the terminal. The first sixel occupied
  198 by 95 pixels. After the native size fix exactly 17,280 blue pixels appeared, matching
  192 by 90. The same color counts returned on resizing, closing and reattaching and scrolling
  back after the images left the screen. The server and window logs showed no errors or panics.
  These are helper and terminal checks. No live agent or real desktop participated.
- Ordinary placements draw above the grid. Partial erasure drops a whole placement. Live row
  renumbering (#314) can move an anchor. Kitty deletion covers all visible placements and
  by-ID selectors. Relative placements and image numbers remain outside the tested subset.
  The [user guide](../../user/inline-images.md) describes the resource limits and visible behavior.

- Two red overwrite checks exposed stale pictures after ordinary ASCII, wide text and wrapping.
  Two more showed incorrect placement after a soft wrap above the image and after a partial
  scroll. The revised path moves surviving anchors with their rows and clears intersecting
  placements while retaining named sources. A rerun passed 19 image cases, 9 iTerm2 cases
  and 2 shared palette cases with zero failures.
- Source pressure previously blocked the next transfer after eviction. The pressure tests now
  cover five transfer headers and ED 3. Seven graphics module checks passed with zero failures.
  The first gate flagged the scroll callbacks for missing semicolons. The focused VT Clippy
  rerun passed after adding them.

### Static probes for #56

Decode each JSON string to bytes independently. Feed an in-memory terminal only. Never echo the
decoded strings to the test runner's terminal. Each case starts on a clean 10-column, 3-row grid
with 9 by 17 pixel cells. Prefix it with `CSI 2 ; 3 H` and append `CSI 6 n` for a one-based cursor
report. Spaces in the prose separate fields. CSI means ESC followed by `[` and ST means ESC
followed by a backslash.

```json
{
  "kitty-query": "\u001b_Ga=q,i=31,t=d,f=24,s=1,v=1;/wAA\u001b\\\u001b[c",
  "kitty-show": "\u001b_Ga=T,i=32,p=2,t=d,f=24,s=1,v=1,c=1,r=1,C=1;/wAA\u001b\\",
  "sixel-query": "\u001b[c\u001b[?2;1;0S",
  "sixel-show": "\u001bP0;1;0q\"1;1;1;6#1;2;100;0;0#1~\u001b\\",
  "iterm-query": "\u001b]1337;Capabilities\u001b\\",
  "iterm-show": "\u001b]1337;File=inline=1;size=69;width=1;height=1;preserveAspectRatio=0:iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAY3Y2wAAAAAElFTkSuQmCC\u0007"
}
```

| Probe | Expected behavior of a supporting terminal | Before image dispatch, replies enabled |
|---|---|---|
| kitty-query | Test one red RGB pixel over the direct medium. No storage, placement or movement. Return `APC G i=31;OK ST` before the DA1 response. | DA1 alone, `CSI ? 62 ; 22 c`. |
| kitty-show | Place image 32, placement 2, in one cell at row 2, column 3. Return `APC G i=32,p=2;OK ST`. Keep the cursor there because `C=1`. | No placement or graphics reply. |
| sixel-query | DA1 includes parameter 4. A successful XTSMGRAPHICS read returns `CSI ? 2 ; 0 ; width ; height S`. No movement. | DA1 alone, without 4. |
| sixel-show | Six red pixels in a single vertical column at the top left of row 2, column 3. With sixel scrolling enabled and mode 8452 reset, the cursor stays there. No acknowledgement. | No placement or reply. |
| iterm-query | A feature report for full file support contains the boolean code `F` in `OSC 1337 ; Capabilities=… ST`. No movement. | Silent. The inventory excludes this report. |
| iterm-show | Stretch the 69-byte red 1 by 1 RGB PNG to one cell at row 2, column 3. End at row 2, column 4, with no acknowledgement. BEL and ST both terminate it. | No placement, movement or reply. |

The table describes reference behavior for the specified inputs. It grants no new capabilities.
Promote the expectations into the [conformance corpus](../../engineering/witty-vt/principles.md#the-conformance-corpus)
with the deciding source passages as those operations are implemented.

- [Kitty graphics](https://sw.kovidgoyal.net/kitty/graphics-protocol/) defines direct chunks of at most
  4,096 base64 bytes, the query before DA1, acknowledgements with IDs and the cursor policy
  (version 0.20.0 or newer for `C=1`). Here APC is ESC followed by `_`. The payload `/wAA` decodes to
  `ff 00 00`. The static subset supports direct multi-chunk data, zlib over packed pixels,
  named placement, put, deletion and virtual placements selected by Unicode placeholders. Animation,
  file and shared-memory operations are excluded.
- [DEC's VT330/VT340 guide §2.14](https://vt100.net/dec/ek-vt3xx-hr-002.pdf#page=105) describes the
  sixel DCS. The raster attributes specify square pixels. Register 1 is red and `~` sets all six bits.
  [xterm 414's cursor calculation](https://github.com/ThomasDickey/xterm-snapshots/blob/fe8ad111b0c8da7193a055341890a4703d49cd2f/graphics_sixel.c#L286-L309)
  leaves this short raster on its original text row. [Xterm controls](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
  distinguish graphics size from window size. The static subset uses 256 color registers,
  square pixels and a fresh palette for each image. Mode 80 starts drawing at the screen
  origin and mode 8452 advances the cursor to the right. Resetting mode 1070 shares registers.
- [iTerm2 inline images](https://iterm2.com/documentation-images.html) defines the cell units and
  inline flag. Its [image writer](https://github.com/gnachman/iTerm2/blob/156c65f7cf6bbf9cda886673313d3c14214c5777/sources/InlineImages/VT100InlineImageHelper.m#L547-L571)
  advances by the image width on its final row. [Feature reporting](https://iterm2.com/feature-reporting/)
  covers downloads as well as inline media. Inline-only support would be insufficient evidence for
  advertising the full feature. The ordinary 1 MiB OSC limit still applies outside the bounded
  image transfer path. No probe requests a download.

**Helper evidence.** ImageMagick 7.1.2-37, run with an empty environment apart from system PATH and
an unused HOME, produced the following bytes for `magick -size 1x6 xc:red sixel:-` captured in a pipe.
The trailing graphics newline is part of this helper's output. The separate hand-written probe omits
it to keep the cursor check independent of that operation.

```json
"\u001bP0;0;0q\"1;1;1;6#0;2;100;0;0#0~-\u001b\\"
```

ImageMagick decoded both rasters to six red RGB triples and the PNG to one. Strict base64 decoding
of each kitty payload gave one red triple. Before image dispatch, a local harness fed the six probes, the helper capture
and the ST variant of iterm-show to `witty_vt::Terminal::feed` at every two-part split, including the
ends. A deliberately inserted printable byte failed the cursor check. The unmodified inputs passed
520 split checks with 0 failures. Every cursor report was `CSI 2 ; 3 R`, with only the two requested
DA1 replies preceding their reports. A trailing `Z` was the only printable cell in each fresh grid.
These baseline checks measure framing only. They give no agent-native or rendered-pixel evidence.

### Pre-commit gate

The full workspace check passed 413 script checks and 8,999 Rust tests with 56 ignored and no
failures. Dependency checks passed. The static subset and the verification boundaries above
apply to the completed checklist. No live agent session was used.
