# Preview local media from a terminal path

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

Start with #155, [the approved interaction](../specs/2026-12-09-previews-design.md), ADR-0036 and
[the link guide](../../user/links.md). This plan needs no change to the terminal protocol.

## 1. Verify the reader and choose the decoders

- [ ] Trace a file from `LinkAt` through `witty-ui/src/app/links.rs`, `link_worker.rs` and `link_pill.rs`.
      Check what the worker already caches, its late answers and the separate open lane. Recheck
      `witty-preview/src/{lib,local,desktop}.rs` and `witty-platform`'s regular-file open.
- [ ] Review the candidates in the design against `Cargo.lock`, supported formats, actual header and
      allocation limits, feature flags, compiler floor, licence and `cargo deny`. Bring the owner a
      recommendation for the smallest usable set in `witty-preview` and the proposed limits. A transitive
      dependency still needs review before direct use. Compare a separate decode worker with sharing
      existing checks, especially when one mount or decoder hangs. Preserve the approved card layout.

## 2. Read bounded metadata and thumbnails

- [ ] Extend the reader and its fakes together. Bind metadata and reads to the same verified open file.
      Return name, size, modified time and sniffed type, then image format and dimensions, audio tags,
      codec, duration, rate and cover art, or MP4/MOV dimensions, codec and duration. Keep generic
      details for MKV/WebM (#155). Do not fetch URLs, play media or decode video frames.
- [ ] Begin with `a_png_named_txt_is_still_an_image`, `an_mp3_is_audio` and `an_mp4_is_video` in
      `witty-preview/src/local/tests.rs` for type detection. Use valid tiny synthetic media for decoding.
      Check missing tags, a huge embedded cover, malformed lengths, truncated input and dimensions whose
      product overflows. Test an open racing replacement with the nonregular files in `a_fifo_is_not_a_file`
      and `dev_zero_is_not_a_file`. A refused thumbnail must leave safe details usable.
- [ ] Bound reads, work and decoded bytes before allocation, including embedded art. Check both sides of
      the agreed file, pixel and thumbnail limits. Preserve aspect ratio. Reject stale cached content
      after replacement or modification and prove a long stream of distinct files evicts old entries.

## 3. Load only while armed

- [ ] Trigger preview work only after Ctrl arms a local media link. Keep one decode in flight per
      window with bounded pending work and cache bytes. A timeout must leave the card usable. Do not
      spawn replacement threads indefinitely. Keep ordinary links and opens responsive and shutdown
      bounded. Start from `a_hover_after_a_stuck_one_is_answered` and
      `an_open_is_not_held_behind_a_stuck_file_check` in `app/link_worker/tests`.
- [ ] Tie each result to its request, terminal, target and visible cells. In `app/links_tests/hover.rs`
      use `a_stale_reply_is_dropped` and `scrolling_while_the_worker_checks_drops_the_file` for a late
      result after a scroll, tab switch or new target. Retain a valid hover across an identical repaint.

## 4. Show and open

- [ ] Grow the pill into the chosen large card, thumbnail above details and Open in the named app.
      Check viewport edges with `the_pill_flips_above_at_the_bottom_row` and metadata containing control
      and bidi characters with `pill_text_escapes_controls_and_bidi`. Crossing from link to card and
      releasing Ctrl keeps it usable. Escape, leaving both, losing the target or opening a modal ends it.
      Keyboard activation must reach the same action without sending input to the terminal.
- [ ] Revalidate on click using the existing desktop path. In `app/links_tests` extend the states from
      `ctrl_click_on_media_opens_with_the_desktop` and `a_file_that_became_a_script_after_the_hover_is_refused_on_click`.
      Cover a refused opener, missing file, changed type and late failure. Keep plain text, URLs and
      mouse reporting intact.
- [ ] Run `cargo test -p witty-preview` and `cargo test -p witty-ui --lib`. Inspect a screenshot,
      cover art and video details in an isolated window. Check plain hover does no decode and a
      disappearing file cannot open. Update the link guide and retire the completed preview design
      with this plan once #155 is reconciled.
