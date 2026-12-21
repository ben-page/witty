# Finish v2 terminal compatibility

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

## 1. Reconcile the inventory

- [ ] Read [the inventory](../../engineering/vt-inventory.md), decisions and grouped keys as well
      as table rows. Run `rg '\| v2 \|' docs/engineering/vt-inventory.md`. For each key find the
      current dispatch, query or presentation path, a test and the observed result. The comparison
      engine columns describe other terminals. Check the pinned crates, current corpus and protocol
      sources before assigning missing behavior. Follow ADR-0059 for reference engines.
- [ ] Verify the OSC 8 path (#61) from `osc8_links_written_cells` in `witty-vt/tests/sequences/hyperlinks.rs`
      through `link_at_answers_an_osc8_link` in `witty-server/tests/queries.rs`. Include reflow,
      scrolling and clearing. Coordinate changes with #65. Resolve each remaining group below in
      a compiling increment, adding corpus cases and recording the owner's rulings.

## 2. Answer what a program can use

- [ ] For XTVERSION, XTGETTCAP, DECRQSS, XTQMODKEYS, DECXCPR and OSC 99 capability requests, verify
      the request and its reply as a pair. Report Witty's real identity and supported settings.
      Use `dsr_reports_status_and_cursor_position` and `replies_respect_the_reply_policy` in
      `witty-vt/tests/sequences/replies.rs`, `osc99_reports_each_chunk_raw` in `sequences/osc.rs`,
      and `capability_query_is_answered_in_band` in `witty-server/tests/status.rs`. Check disabled
      replies, malformed/unknown names, multiple queries in one feed, chunk splits and order with
      status and graphics replies. Bound reply traffic.

## 3. Show the right colors

- [ ] Implement missing palette and foreground/background/cursor operations including OSC 4,
      10–12, 104 and 110–112, their queries, chained parameters, terminators, resets and reverse
      video (mode 5). Check styled and colored underlines all the way to pixels per inventory
      decision 3. Use `gradient_keeps_every_visible_color` in `witty-vt/tests/ops/styles.rs`,
      `ris_restores_the_power_on_state` in `sequences/reset.rs` and `renders_grid_offscreen` in
      `witty-render/tests/gpu_smoke.rs`. Verify a change to an already drawn cell, invalid colors,
      a hidden terminal becoming visible and independent terminal overrides.
- [ ] For #68 check the desktop settings port and profile schema. Review a light/dark pair, fallback
      when the portal is unavailable, and precedence between a user scheme and terminal overrides.
      Test live changes, CSI ? 996 n, the 997 reply and mode 2031 subscription. Exercise setting
      changes using `status_thresholds_follow_the_file` in `witty-server/tests/live_settings.rs`.
      Ensure a second window, reattach or unchanged theme cannot send duplicate notifications.

## 4. Grid operations and graphemes

- [ ] Group DECLRMM, DECSLRM and backward/forward index. Exercise origin mode, CR, wrap, scrolling,
      insertion, deletion, resize and saved cursor ambiguity with margins disabled. Use
      `index_scrolls_at_the_bottom_margin` in `witty-vt/tests/ops/scroll.rs` and
      `resize_resets_origin_mode` in `tests/storage.rs`. Check DECST8C against custom tab stops
      from `hts_and_tbc` in `tests/ops/tabs.rs`.
- [ ] Check mode 2027 against the pinned Unicode version. Review any required dependency first.
      From `zero_width_marks_are_kept` in `witty-vt/tests/text.rs` and `positions_survive_a_column_resize`
      in `witty-term/tests/wire.rs` exercise split UTF-8, joined emoji, combining sequences at the
      margin, narrow resizes, selection and copy. Retain legacy behavior with the mode off.

## 5. Clipboard policy and verification

- [ ] Agree on consent, ownership and limits before connecting OSC 52 to a desktop clipboard.
      Keep reads off by default. Distinguish clipboard, primary selection, read, write, clear,
      malformed input and refusal. Use `a_question_a_lost_window_left_open_is_asked_again` in
      `witty-server/tests/agents/consent.rs` for a lost responder and `input_to_a_terminal_neither_shown_nor_previewed_is_dropped`
      in `tests/overview.rs` for hidden terminals. Verify a denied, stale, oversized or invalid
      request cannot disclose or replace clipboard contents. Check reply ordering and timeouts.
- [ ] Run engine, adapter, server and affected client tests and corpus. Compare every v2 key and
      prose decision with the result, including handoff, reset and missing desktop services.
      Record coverage and limitations in the engine docs and settings guide.
