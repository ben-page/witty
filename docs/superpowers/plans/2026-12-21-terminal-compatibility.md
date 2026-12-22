# Finish v2 terminal compatibility

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

## 1. Reconcile the inventory

- [x] Read [the inventory](../../engineering/vt-inventory.md), decisions and grouped keys as well
      as table rows. Run `rg '\| v2 \|' docs/engineering/vt-inventory.md`. Identify the dispatch,
      query and presentation paths in the ledger.
- [x] Verify each remaining key with a test and record the observed result. The comparison engine
      columns describe other terminals. Check the pinned crates, current corpus and protocol
      sources before assigning missing behavior. Follow ADR-0059 for reference engines.
- [x] Verify the OSC 8 path (#61) from `osc8_links_written_cells` in `witty-vt/tests/sequences/hyperlinks.rs`
      through `link_at_answers_an_osc8_link` in `witty-server/tests/queries.rs`. Include reflow,
      scrolling and clearing. Keep #65's detector independent of the OSC 8 query.
- [x] Resolve each remaining group below in a compiling increment, adding corpus cases and
      recording the owner's rulings.

## 2. Answer what a program can use

- [x] For XTVERSION, XTGETTCAP, DECRQSS, XTQMODKEYS, DECXCPR and OSC 99 capability requests, verify
      the request and its reply as a pair. Report Witty's real identity and supported settings.
      Use `dsr_reports_status_and_cursor_position` and `replies_respect_the_reply_policy` in
      `witty-vt/tests/sequences/replies.rs`, `osc99_reports_each_chunk_raw` in `sequences/osc.rs`,
      and `capability_query_is_answered_in_band` in `witty-server/tests/status.rs`. Check disabled
      replies, malformed/unknown names, multiple queries in one feed, chunk splits and order with
      status replies. Bound reply traffic.
- [x] Enable the owner-approved version
      and capability queries in the adapter. Verify ordering with graphics replies once #56 is available.

## 3. Show the right colors

- [x] Implement missing palette and foreground/background/cursor operations including OSC 4,
      10–12, 104 and 110–112, their queries, chained parameters, terminators, resets and reverse
      video (mode 5). Check styled and colored underlines all the way to pixels per inventory
      decision 3. Use `gradient_keeps_every_visible_color` in `witty-vt/tests/ops/styles.rs`,
      `ris_restores_the_power_on_state` in `sequences/reset.rs` and `renders_grid_offscreen` in
      `witty-render/tests/gpu_smoke.rs`. Verify a change to an already drawn cell, invalid colors,
      a hidden terminal becoming visible and independent terminal overrides.
- [x] For #68 check the desktop settings port and profile schema. Review a light/dark pair, fallback
      when the portal is unavailable, and precedence between a user scheme and terminal overrides.
      Test live changes, CSI ? 996 n, the 997 reply and mode 2031 subscription. Exercise setting
      changes using `status_thresholds_follow_the_file` in `witty-server/tests/live_settings.rs`.
      Ensure a second window, reattach or unchanged theme cannot send duplicate notifications.

## 4. Grid operations and graphemes

- [x] Group DECLRMM, DECSLRM and backward/forward index. Exercise origin mode, CR, wrap, scrolling,
      insertion, deletion, resize and saved cursor ambiguity with margins disabled. Use
      `index_scrolls_at_the_bottom_margin` in `witty-vt/tests/ops/scroll.rs` and
      `resize_resets_origin_mode` in `tests/storage.rs`.
- [x] Check DECST8C against custom tab stops from `hts_and_tbc` in `tests/ops/tabs.rs`.
- [x] Check mode 2027 against the pinned Unicode version. Review any required dependency first.
      From `zero_width_marks_are_kept` in `witty-vt/tests/text.rs` and `positions_survive_a_column_resize`
      in `witty-term/tests/wire.rs` exercise split UTF-8, joined emoji, combining sequences at the
      margin, narrow resizes, selection and copy. Retain legacy behavior with the mode off.

## 5. Clipboard policy and verification

- [x] Agree on consent, ownership and limits before connecting OSC 52 to a desktop clipboard.
      Keep reads off by default. Distinguish clipboard, primary selection, read, write, clear,
      malformed input and refusal. Use `a_question_a_lost_window_left_open_is_asked_again` in
      `witty-server/tests/agents/consent.rs` for a lost responder and `input_to_a_terminal_neither_shown_nor_previewed_is_dropped`
      in `tests/overview.rs` for hidden terminals. Verify a denied, stale, oversized or invalid
      request cannot disclose or replace clipboard contents. Check reply ordering and timeouts.
- [ ] Run engine, adapter, server and affected client tests and corpus. Compare every v2 key and
      prose decision with the result, including handoff, reset and missing desktop services.
      Record coverage and limitations in the engine docs and settings guide.

## Verification ledger

At `8532dfa54`, `rg '\| v2 \|' docs/engineering/vt-inventory.md` gives 35 data rows plus the counts header.
The inventory describes both halves of each query, and repeats some operations under engine behavior.
The following groups cover those rows, including the underline decision outside the table.

| Group | Observed in the first prototype |
|---|---|
| OSC 8 and hyperlink storage (#61) | The engine retains the URI across reflow and scrolling. Clearing history removes the old position. The server returns the linked target in `link_at_answers_an_osc8_link`. #65 can reuse this path. Desktop click behavior was outside this check. |
| DECST8C | Custom stops become stops at 9, 17 and so on within the current width. Resize and handoff preserve that boundary. |
| DECXCPR and XTQMODKEYS | The cursor policy controls the private report. The mode policy controls resource 4. Tests cover origin, pending wrap, malformed parameters, split feeds and reply order. |
| DECRQSS | Under the mode policy, `m`, `SP q`, `r`, `*|` and `>4m` return live settings. All other inventory selectors, including horizontal margins, currently get negative replies. |
| XTVERSION and XTGETTCAP | Engine opt-ins. The adapter still uses the v1 default and stays silent. Tests cover the identity, terminal description, indexed and direct color, live key modes, unknown names, limits, cancellation and pending ESC across handoff. |
| OSC 99 | A capability query reaches the adapter only when status replies are enabled. It is answered in PTY order. Tests cover invalid framing, splits, pending title chunks and the batch reply cap. |
| Palette, dynamic colors, reverse video, underlines | OSC 4, 10–12, 104 and 110–112 update terminal state and answer queries. A new view or changed palette carries the colors and reverse flag. Encoded rows keep the underline style and color. The offscreen GPU check compares each style on the same grid before and after palette changes. |
| Theme (#68) | `unknown_sequences_produce_nothing` covers 996. No 997 report or mode 2031 in the CSI and mode tables. `witty-platform/src/desktop.rs` asks the portal for a font. `witty-config/src/schema/profiles.rs` has no scheme pair. |
| Horizontal margins, backward and forward index | `dispatch/esc.rs` consumes 6 and 9, `dispatch/csi.rs` accepts parameterless SCOSC only, and `state/modes.rs` lacks 69. The scroll and resize tests exercise vertical margins. |
| Grapheme clustering | Mode 2027 reports unknown. The width test pins Unicode 18.0.0. The lockfile's `unicode-segmentation` 1.13.3 tables say 17.0.0. A dependency and version decision is needed before enabling clustering. |
| OSC 52 | The OSC table consumes reads, writes and clear requests without a reply. Desktop access and consent are undecided. |

### Rulings for owner review

- Follow xterm-snapshots `fe8ad11` for DECST8C (5, zero or omitted). Resetting all future
  columns would add stops on grow that xterm leaves clear. DECXCPR selects the inventory's explicit
  page 1, as on VT330/420. A program expecting the shorter xterm VT220 form could reject it.
- Report settings that Witty tracks. Rejecting unsupported DECRQSS settings and XTQMODKEYS resources
  avoids promising unavailable controls. A program probing an unimplemented selector may fall back.
  Report the host cursor as 0 and omit link data from SGR. Keep the query body to 512 printable
  bytes. An invalid request carries a single NUL through a handoff, so a bell cannot ring twice.
- Keep version and terminal-capability replies independently opt-in pending approval. Use Witty and
  the package version for XTVERSION, the child's `xterm-256color` for TN, 256 for Co, 8 for RGB and
  the live encoder for the key subset documented in the engine operations. A list ends at the
  first unknown name. A malformed list, more than 32 names or a reply over 4 KiB yields a negative
  response. A larger static database could answer more keys but could misdescribe the active modes.
- Require an empty OSC 99 payload, a 1–64 character kitty identifier and `p=?`. Advertise title,
  body, `o=always` and urgency 0/1/2. Actions and sound are unavailable. The tray conflates
  unfocused and invisible, so neither condition is advertised.

### Questions at the prototype stage (resolved below)

- The owner approved reporting page 1, Witty’s package version and the supported capability
  subset. Enable these replies in the adapter and verify the actual PTY responses.
- Choose the source of per-terminal colors, the precedence of profile and terminal overrides,
  and the fallback when the settings portal is unavailable (#68). Review the wire changes for
  styled underlines alongside the image plan. Avoid two windows independently reporting a theme.
- Confirm a Unicode 18 segmentation dependency for mode 2027 or explicitly accept the Unicode 17
  segmentation differences. Keep legacy widths with the mode off.
- The OSC 52 ruling and its evidence are recorded below.

### Checks for this increment

- Five tests exposed the missing tab and CSI behaviors. The OSC 8 negative control retained the
  position before ED 3. The focused rerun passed 24, failed 0. The scripted server OSC 8 test
  passed 1, failed 0 with a temporary socket. The sandbox refused its first bind.
- XTVERSION initially failed to compile without the new reply kind, then returned no bytes. The
  corpus rejected `replies_on` until the loader supported opt-ins. All three DECRQSS tests and
  all three XTGETTCAP tests initially returned no reply. Each new corpus behavior also failed
  before dispatch. The focused version and DCS reruns passed 7, failed 0.
- Missing OSC 99 support and framing failed three adapter tests, one server test, one engine
  test and the corpus. Focused reruns passed 9 adapter, 10 server status and 2 sequence tests,
  failed 0. These counts overlap the package runs.
- `cargo test --locked -p witty-vt -p witty-term -p vt-diff --no-fail-fast` passed 1,267, failed 0,
  ignored 0. `cargo clippy --locked -p witty-vt -p vt-diff --all-targets -- -D warnings`, formatting
  and `git diff --check` succeeded.
- `scripts/check-vt-reference.sh` passed 43, failed 0. Both comparison engines kept custom stops
  and missed DECXCPR, XTQMODKEYS and DECRQSS, eight recorded failures. Their adapters cannot
  express notification events or opt-in reply settings. Those cases count as unsupported.
- Graphics interleaving needs #56. The full gate, GUI, live theme and clipboard were outside this increment.

### Owner decisions after the prototype

- Enable the verified identity and capability replies, with page 1 in DECXCPR.
- Keep OSC 52 reads disabled. Ask once per focused terminal write or clear, with the terminal
  name, size, Deny and Allow once. Deny after 15 seconds, on focus loss or above 1 MiB.
- Keep the current scheme as default and fallback. A configured light/dark pair on a profile
  follows the desktop. Terminal color overrides win until reset. One server answers theme
  queries and sends subscription notifications.
- Enable grapheme clustering only on mode 2027 request using the locked Unicode 17 segmenter.
  New Unicode 18 sequences can segment differently. Preserve legacy widths while disabled.

### OSC 52 write consent

- The owner chose one prompt per focused regular clipboard write or clear. A question names the
  terminal and decoded byte count. Deny and Allow once are the only choices. Focus loss or
  15 seconds revokes the request. Reads, primary selection, cut buffers and multiple targets
  receive no access and no reply.
- [xterm's OSC table](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) specifies the
  selection field and base64 encoding. [kitty's clipboard controls](https://sw.kovidgoyal.net/kitty/conf/#opt-kitty.clipboard_control)
  separate selection access and clipboard access. Under principle 5 the new corpus case treats
  `c` and the empty selector as the regular clipboard only. The engine emits a request for
  a write and for a clear with an empty payload. The adapter rejects malformed base64. A query never
  generates a reply.
- The parser's ordinary OSC cap is 1 MiB. Only regular clipboard writes get space for the
  header and base64 expansion. Decoded UTF-8 must fit 1 MiB and have no NUL. A reader batch
  and the router's pending slot keep one request each. While a question is pending, a new
  request cannot substitute different text for a payload the user is deciding on.
- Client 70 and server 41 and 42 were the initial wire indices before integration with the
  other phase branches. The first goldens failed for missing variants. The server sends a
  question with size and request number. Only after checking the responder, live focused
  terminal, deadline and one-time approval does it send the pending text to that same window.
  The window checks focus, terminal, approval, request number, size and deadline again.
- Protocol goldens passed 40 and round trips passed 3. The sequence and adapter tests first
  failed for missing event types. One OSC 52 sequence and 15 adapter and batch tests passed,
  including exact capacity and interleaved status replies. The router initially lacked the
  answer handler. The first rerun passed 18 including pending event bounds, focus, hidden
  terminals, a stale or wrong responder, refusal, expiry and replay.
- A full reset initially left a pending write active. The router now revokes it on the root
  status clear, including reset. A filtered C0 byte had also turned a malformed value into a clear.
  The parser rejects that request and preserves both BEL and ST termination, even at a split ST.
  The rerun passed 20 server, 16 adapter and batch, and one sequence test. The router tests also
  verify the question does not follow a reattached terminal.
- The corpus initially lacked the new clipboard event names. The reference run reported a pass
  for `osc52_requests_only_the_regular_clipboard_and_never_replies`. The conformance tests passed
  eight and the source checks seven after the color case's stale quote was fixed.
- Four initial headless UI cases passed after implementing the missing handler. A wider overlapping
  dialog, paste and relaunch run passed 76. The module-name test caught the missing app module
  description. All 12 UI layering tests passed after adding it.
- The private desktop probe used a raw PTY, sandbox configuration, private session bus and Xvfb.
  It confirmed exact write and clear bytes, but the prompt on an idle window stayed drawn after
  expiry. The next request was refused because an earlier repaint displaced the timeout wakeup.
  Each pass now renews the wakeup for the remaining time, and a new question checks expiry first.
- All five focused UI tests passed, including the idle timeout regression. In a second private
  Xvfb run, approving an ST-terminated write set the clipboard to `abc`. An approved clear
  set it to empty. After another write, denial, query, primary selection, malformed data,
  focus loss and an idle timeout left `abc` intact. The expired prompt closed and a new clear
  succeeded. The raw PTY received zero bytes throughout. The server logged no warnings.
  The window logged X11 settings, monitor and private portal warnings. Native Wayland was
  outside the probe. Desktop writes have no delivery acknowledgement.
- Three additional parser checks reproduced lost rejection on handoff or a filtered control
  splitting a zero-prefixed OSC number. The parser now remembers the filtered control through
  handoff and checks the final decimal number. The isolated parser test run passed all 47
  after the fix.

### Terminal colors and styled underlines

- Rulings for owner review follow [xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html),
  [XParseColor](https://www.x.org/releases/X11R7.7/doc/libX11/libX11.html) and
  [Contour theme reports](https://contour-terminal.org/vt-extensions/color-palette-update-notifications/).
  OSC 4 processes up to 256 pairs per request, ignoring further pairs to limit reply amplification.
  A program can query the whole palette in one request. Hex colors use the high bits for #RGB
  and scale each component for rgb:r/g/b. Named X11 colors remain outside this increment.
- Programs override the current host defaults per terminal. Resets reveal the latest profile.
  RIS drops the overrides. Handoff restores them and the mode 2031 subscription, including a
  pending color query. Status reply policy covers queries and subscribed reports. An engine
  without a host palette reports dark. Mode 5 exchanges the default foreground and background
  and both ANSI black/white pairs when drawing.
- Newly shown views receive a palette. The server compares overrides with the last successful
  push before allocating a replacement. Unchanged full frames and ordinary deltas keep it.
  A split palette reset stays explicit. The first inline palette grew the tray event to 208 bytes.
  The wire now boxes a replacement only when needed. The five underline shapes share the existing quad per cell.
  SGR 58 colors the underline independently. Hovered and armed links keep their own color.
- Initial tests caught missing color APIs and replies, 257 replies to a request capped at 256,
  missing grid colors and no pixels of the requested underline color. The reruns passed 2 adapter
  tests, 20 server push tests including independent terminals, split updates and retry,
  61 terminal view tests and 11 Vulkan offscreen tests with lavapipe. The pixel check compared five distinct
  masks, then the reversed background and byte-for-byte restoration of the original grid.
- The combined engine and wire run passed 490 VT unit tests, 148 sequence tests, 15 terminal
  tests, 120 protocol unit tests and 42 golden tests. Three wire round-trip tests passed.
  The comparison run passed all 550 cases on Witty. The reference audit and 15 corpus and
  source checks passed. Both comparison adapters emitted no palette or dynamic color replies,
  reported modes 5 and 2031 as unknown and omitted the theme report. Eight differences were
  recorded for the four cases in `03-colors.toml`.

### Replies, horizontal margins and grapheme clusters

- The owner-approved adapter settings produced the expected package version, terminal
  capabilities and status in order on a real PTY. The keyboard integration run passed
  three tests, failed zero. DECRQSS now reports horizontal margins for `s` as well.
- Horizontal margins initially failed for origin, editing and handoff. A separate regression
  found that promoting a narrow heart with VS16 left a leading spacer in a partial
  rectangle. The width change now leaves a blank at a partial edge. Six horizontal tests
  passed, failed zero. The comparisons record where Rio and Alacritty differ.
- Mode 2027 uses the workspace's existing unicode-segmentation 1.13.3. Grapheme tests
  exercise byte splits, width changes, text extraction, handoff, resize and legacy widths.
  [Operations](../../engineering/witty-vt/operations.md) records the table versions and cell limits.

### Desktop color preference

- The settings loader preserves profile pairs on rewrite. Both unknown names and an array
  with the wrong length are rejected. [ADR-0069](../../adr/0069-terminal-color-ownership.md)
  records the fallback, authority, detached state and override precedence.
- The fake portal test initially lacked the settings reader. The pending-sample test first
  confused a window with no reply yet with a desktop without a preference. Two targeted
  checks now pass. Five live settings tests passed, including the focused profile and
  repeated subscriber reports. A new window waits for its first sample.
- A synthetic Settings service on a private D-Bus and a private Xvfb display drove a real
  server, window and PTY. The client read the dark setting on startup. It then observed
  light twice, dark, light and no preference. A subscribed program received one report per
  change and no duplicate. Its OSC 10 foreground override survived a change of scheme.
  The server log was free of warnings. The window logged X11 monitor and settings warnings.
- Before integration the full gate passed 8,994 Rust tests and 413 script checks, with
  57 ignored tests. The first run caught a missing profile column in the documentation
  check. Registering the schemes column alongside the other profile fields fixed it.
  A combined probe for graphics and terminal replies failed at split zero before rebase.
- Integration on the workspace and images branch point required protocol 58. At every byte
  split the reply stream kept status, image query, DECRQSS, desktop color, version and cursor
  in order. An initially failing clipboard test found that the group could stay armed after
  the question. Stop the group before asking. The ten focused clipboard and broadcast tests,
  44 golden tests, 38 wire checks and 43 reference checks passed.
