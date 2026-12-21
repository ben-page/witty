# Display images transmitted by terminal programs

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

#56 covers kitty graphics, sixel and iTerm2 OSC 1337. A local path must never be required for an image
sent over a PTY. Deliver a static image from program output through to pixels early, then expand coverage.

## 1. Establish the contract

- [ ] Check the [inventory](../../engineering/vt-inventory.md), [engine architecture](../../engineering/witty-vt.md),
      ADR-0020, ADR-0055 and ADR-0060. Read the protocol owners' current specifications and check actual
      agent or helper output. Record the version, query, payload, placement, cursor and expected reply
      for a minimal example of each protocol. Write synthetic fixtures. Use the corpus process for
      byte-level rulings. Keep unsupported operations explicit in the matrix.
- [ ] Review the expensive choices with the owner before committing to an API. Compare host workers
      decoding once per terminal with per-window decoding of bounded source data. The former shares
      results but expands wire traffic and exposes the server to decoders. The latter repeats work
      and must keep dimensions, cursor movement and replies deterministic even while detached.
      Prefer window decoding where geometry can be validated independently. Resolve asynchronous
      errors, decoder dependencies, memory ceilings and the upgrade policy in the design review.
      Keep I/O and threads out of `witty-vt` and decoding off the PTY and render loops.
- [ ] Recommend direct data first. Decide explicitly how to reply to file, shared memory, transfer
      and animation requests. Printed bytes alone must never authorize access to host files, saving a
      download or fetching a URL. Document omissions against #56 instead of claiming full support.

## 2. Establish geometry and placement

- [ ] Trace cell and drawable pixel dimensions from a window to the PTY and query replies. Resolve
      which window supplies dimensions on a second view, detached terminal, DPI change or Overview
      resize. Cover CSI 14 t, CSI 16 t and XTSMGRAPHICS. Start with `replies_respect_the_reply_policy`
      in `witty-vt/tests/sequences/replies.rs` and `a_preview_resize_of_a_shown_terminal_applies`
      in `witty-server/tests/overview.rs`. Preserve reply ordering with adjacent queries.
- [ ] Model separate image data and placements, scoped to a terminal and screen. Exercise reuse,
      replacement, partial overlap, erasure, overwrite, deletion and clipping. Verify scrolling,
      reflow, history eviction, resets and alternate screens against `links_survive_reflow`,
      `erased_scrollback_positions_are_gone_and_never_reused` and `alternate_positions_end_with_their_session`
      in `witty-vt/tests`. Account for live row renumbering (#314). Check stale decode completions
      after an ID is reused. Release data when references and outstanding work end.

## 3. Take one kitty image through the full path

- [ ] Begin with a tiny direct pixel payload and a query. Check APC recognition beside
      `apc_pm_sos_are_consumed_to_st` in `witty-vt/src/parser/tests.rs`. Feed every split point,
      cancellation and an unknown APC followed by printable text. Bound declared and actual lengths,
      pending chunks, dimensions, total pixels, decompression and outstanding work independently.
- [ ] Send the placement and bounded image content via `witty-term` and `witty-protocol`. Test
      malformed lengths before allocating, coalesced updates, a client missing an earlier image,
      a slow reader and a second window. Use `server_messages_are_pinned` in `witty-protocol/tests/golden.rs`,
      `detach_and_reattach_keeps_terminals_running` in `witty-server/tests/session.rs` and
      `preview_streams_screen_and_typing_reaches_it` in `overview.rs`. A reconnect reconstructs the
      visible screen without repeating old replies. Avoid retransmitting the payload on each text edit.
- [ ] Render through `witty-render`. Use `renders_grid_offscreen` and
      `a_view_the_frame_did_not_prepare_gives_its_buffer_back` in `tests/gpu_smoke.rs` for known pixels,
      clipping to a pane, ordering with text and selection, alpha, scaling, eviction and GPU limits.
      Count encoded and decoded data, pending messages and textures against explicit budgets. Verify
      a flood cannot stall typing elsewhere. Enable capability answers only for working paths.

## 4. Complete each protocol independently

- [ ] Kitty — add chunking, compression, encoded and raw formats, query, transmit, display, put and
      delete, placement keys, quiet/error replies and Unicode placeholders. Interleave two IDs and
      test a missing final chunk, reset mid-stream, an over-budget replacement and a malformed query.
- [ ] Sixel — start from `dcs_hook_put_unhook` and `esc_inside_dcs_aborts_it_unless_it_is_an_st`
      in the parser tests. Cover raster attributes, repeat counts, palettes, background, cursor,
      margins and scrolling, including modes 80, 1070 and 8452. Keep unrelated DCS processing intact.
      Verify DA1's sixel bit with `da1_reply_uses_the_identity` only once display works.
- [ ] iTerm2 — cover inline File and multipart framing, aspect ratio, units, malformed base64,
      conflicting sizes, missing parts and cancellation. Check BEL and ST, the ordinary OSC limit
      (`osc_over_the_cap_is_truncated_and_flagged`), and adjacent title reports. Avoid expanding the
      general OSC buffer to accommodate image payloads.

## 5. Verify across lifecycle boundaries

- [ ] Compare uninterrupted output with a handoff during a sequence and after placement using
      `an_unfinished_sequence_finishes_the_same` in `witty-vt/src/state_vt/tests/parser.rs` and
      `step_1_restores_the_layout_with_screens_and_keeps_ids` in `witty-server/tests/upgrade_new.rs`.
      Check the agreed fallback, no leaked payload text and no stale image after a fresh-shell restore.
- [ ] Run the affected crate tests and corpus, then inspect each protocol in an isolated window,
      including a resize, scrollback and reattach. Record actual agent and helper results separately.
      Publish the supported subset, limitations and resource policy. Reconcile #56 before retirement.
