# 0066. Typing in a preview resizes its terminal

- Status: Accepted; revised 2026-12-21 (#769); revised 2026-12-21 (#771)
- Date: 2026-12-21
- Deciders: owner, Claude session

## Context
[ADR-0043](0043-a-preview-never-resizes-the-terminal-it-shows.md) made the Overview's preview draw a terminal at its
own size, cropped to the box, and never resize it. A terminal wider than the box is cut off, so you can't read an
agent's whole reply or the full line you are typing.

ADR-0043 rejected protocol 17's resizing preview for three costs. Weighed again:

- **The program redraws on every resize.** This is the real cost. Protocol 17 resized twice per peek: when the
  keyboard entered the preview and when it left. Resizing only a terminal the preview rests on or types into, and
  giving its size back when the preview leaves it, costs two redraws for each terminal actually read and none for
  walking the list.
- **The scrollback reflows under the terminal lock (#394).** A window resize costs the same. That belongs to #394
  and the performance wave.
- **Output printed while narrow stays narrow.** That is ordinary terminal behaviour after any resize.

## Decision
This supersedes ADR-0043.

- **Resting resizes.** Once the preview has shown a terminal for `RESIZE_DWELL` (half a second) at one box size,
  in the focused window, it sends `ClientMsg::Resize` with the box's size if the terminal's size differs. Walking
  the list, a window drag that changes the box, an unfocused window and moving the keyboard into the preview send
  none. A terminal one of the window's own panes shows (under the overlay; your active tab's as the Overview opens)
  is not resized by resting: the window takes its size back when the Overview closes, so only typing resizes it.
- **Typing resizes.** Before the first key, text or paste it sends, the preview sends `ClientMsg::Resize` with the
  box's size if the terminal's size differs, and again while you type if the box changes size. A paste sends it
  before the paste dialog shows.
- **The last resize the server received wins.** The server takes a resize from a window that shows or previews the
  terminal (`Reach::Shown`), an empty window's preview included, also for a terminal no window shows. Nothing hands
  a size back over the wire.
- **The preview gives back what it took.** When it stops showing a terminal it resized (another row, no room for
  the box, or the Overview closing), it sends `ClientMsg::Resize` with the size the terminal had before its first
  resize, before it tells the server the preview moved. Closing the Overview of a focused window leaves a terminal
  in one of its own panes to that pane, which takes its size back. A preview gives back only a size it took.
- **A window keeps sending its own size changes while the terminal is at the size it last sent**, focused or not,
  and always sizes a terminal it newly shows. It holds back only once an update shows a size its own sends don't
  explain.
- **A window takes the size back while it is in use:** focused, with its Overview closed (every pane it sizes is
  in its active tab or its shown scratch terminal). In use, it sends its pane's size once for each size the
  terminal is seen at.
- **While its terminal is sized elsewhere, a pane draws it at its real size, anchored bottom-left**, from the
  takeover until the terminal is seen at the pane's size. A smaller terminal leaves the pane's background above and
  to its right; a larger one shows its bottom rows and left columns, cut at the pane. A pane awaiting its own resize
  draws on its grid as before. A press on the pane beside the drawn terminal only focuses the pane.
- **The preview keeps its crop and cursor-following** until the rest or the first key, and for a terminal larger
  than the box that neither has resized.

## Alternatives considered
- **Protocol 17: hold the size while the preview has the keys, then hand it back.** Two resizes per peek, plus
  `ReleasePreviewSize`, `SizeReleased` and a size holder on each side. Giving the size back with an ordinary
  `Resize`, which the last-received rule orders, needs none of them.
- **Scale the terminal into the box with a second, smaller glyph atlas.** At the box's usual 0.37 to 0.5 scale the
  text can't be read.
- **Re-wrap lines at the preview's width in the client only.** It breaks full-screen programs' layout.
- **Freeze the own window's last frame while the terminal is sized elsewhere.** It needs a snapshot and a resync, and
  a live agent looks hung.
- **Anchor bottom-left whenever the terminal's size differs from the pane.** Every new tab and window resize would
  jump for the frames its own resize is in flight.

## Consequences
- Wire: protocol 53 changes the rule for `ClientMsg::Resize` and adds no message (`crates/witty-protocol/src/lib.rs`).
- Server (`crates/witty-server/src/term_op.rs`): resizes are ordered apart from the scroll turn.
  `OpTurn::stamp_resize` numbers each resize as the router takes it, and `OpTurn::resize_ready` runs it unless a
  later-numbered one already ran. Scrolls keep `OpTurn::ready`, the window holding the terminal. A skipped op logs
  `TermOp::gone_why`. `Router::term_op` reaches a resize through `shown_to`
  (`crates/witty-server/src/router/commands.rs`).
- Preview: `PreviewState::resize_to_fit` (`crates/witty-ui/src/overview/preview_state/typing.rs`) asks for the box's
  fit, clamped to the renderer's grid limit, once per fit, and forgets it while the preview is not drawn.
  `PreviewState::size_before_input` sends it before input; `PreviewState::rested`
  (`crates/witty-ui/src/overview/preview_state.rs`) after the rest, run with the seen dwell by
  `ClientApp::overview_seen`, which repaints when the next dwell ends (`PreviewState::dwell_left`).
  `PreviewState::give_back` returns the size from before the first resize: from `follow` and `set_drawn` as
  effects, and from `ClientApp::close_overview`.
- Panes: `ResizeTracker::to_send` and `ResizeTracker::sized_elsewhere` (`crates/witty-ui/src/term_view.rs`), through
  `Mirror::size_to_send` and `Mirror::sized_elsewhere`, decide when a pane sends and whether it is anchored. While a
  window's own sends are in flight, an update at a size it sent, or at the size before the first of them, is stale
  (`Stale`, at most `IN_FLIGHT` sends, which is 8); any other size is a takeover. The sized-elsewhere latch stays on
  through the take-back until the terminal is seen at the pane's size, and a takeover to the pane's own size is
  adopted. Each time a window starts being in use, `ResizeTracker::in_use_again` drops the sends in flight of every
  terminal still sized elsewhere, so a take-back the window never saw land goes out again.
- Drawing: `drawn_rect` (`crates/witty-ui/src/term_view/drawn.rs`) places the terminal; `ClientApp::drawn` and
  `shown` (`app/pointer/hit.rs`) map clicks, selection, links and the IME caret from it, and
  `ClientApp::beside_terminal` makes a press beside it focus-only. The paint callback is clipped to the pane grid.
  egui-wgpu clamps a callback's viewport to the screen, which would squeeze a larger terminal, so witty-render's
  `TermCallback::paint` sets it again unclamped (`callback_viewport`, `crates/witty-render/src/pipeline/viewport.rs`).
  Checked against wgpu-core for Vulkan, DX12 and GL; not verified on Metal (#22).
- Accepted costs:
  - A terminal the preview rests on gets two redraws, into the box and back, and what it prints while at the box's
    size stays wrapped at that width. Each window drag or box change that settles resizes it once more.
  - A program on the alternate screen that does not redraw on SIGWINCH keeps its old frame, cut at the box, as after
    any resize: the alternate screen is truncated, not rewrapped.
  - Typing into the preview of a terminal in your own window's active tab, then closing the Overview, resizes twice:
    the window is in use again and takes its size back.
  - A pane that sent its size before any update, and whose first update already shows a preview's size, holds that
    size until its geometry changes. A preview that sizes a terminal to exactly its size before a window's own sends
    in flight is held too. Both need a preview typed into within one round trip (documented on `Stale`). A take-back
    the window never saw land, followed by the preview re-sending its size, holds only until the window is next in
    use, or until its geometry changes if the window was hidden before it saw its size land (#764). Losing and
    regaining focus while a take-back is in flight sends it once more.
  - A window drag that outruns the server by more than `IN_FLIGHT` sends can take one of its own sizes for a
    takeover: the pane is anchored until its size is seen, with one extra resize if in use.
  - A pane sized elsewhere whose take-back the server never applies stays anchored.
  - Nothing labels a pane whose terminal is sized elsewhere (#765).
- Tests:
  - Server: `a_preview_resize_of_a_shown_terminal_applies`, `a_preview_resize_of_a_terminal_no_window_shows_applies`,
    `an_empty_windows_preview_resize_applies` and `a_resize_of_a_terminal_not_previewed_is_still_dropped`
    (`crates/witty-server/tests/overview.rs`); `a_later_resize_wins_whatever_order_they_run_in`
    (`src/term_op/tests.rs` and `src/router/op_order_tests.rs`); `scrolls_keep_the_holders_turn`
    (`src/term_op/tests.rs`); `a_resize_runs_without_the_turn_unless_a_later_one_ran` (`src/session/ops/turn_tests.rs`).
  - Preview: `typing_in_the_preview_resizes_its_terminal_to_the_box`, `typing_again_sends_no_second_resize`,
    `typing_into_a_preview_that_already_fits_sends_no_resize`, `pasting_into_the_preview_resizes_first`,
    `a_preview_box_that_grows_while_typing_resizes_again`, `a_terminal_resized_elsewhere_is_asked_again`,
    `the_box_fit_respects_the_renderers_grid_limit`, `a_preview_resting_on_a_terminal_resizes_it_to_the_box`,
    `walking_on_before_the_dwell_ends_resizes_nothing`, `a_box_that_changes_size_restarts_the_rest`,
    `an_unfocused_window_resizes_nothing_by_resting` and
    `a_terminal_in_the_windows_panes_is_not_resized_by_resting` (`crates/witty-ui/src/app/overview_resize_tests.rs`);
    `moving_the_preview_off_a_terminal_gives_its_size_back`, `closing_the_overview_gives_the_size_back`,
    `a_preview_with_no_room_gives_the_size_back`, `a_preview_that_resized_nothing_gives_nothing_back`,
    `typing_then_moving_off_gives_the_size_back` and `the_size_given_back_is_the_one_before_the_first_resize`
    (same file); `the_window_wakes_when_the_previews_rest_ends` (`overview/overlay_tests.rs`);
    `focusing_the_preview_sends_no_resize` and `the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed`
    (`app/overview_tests.rs`); `overlay_sends_resize_only_before_input` (`overview/overlay_tests.rs`).
  - Panes: `a_window_in_use_takes_its_size_back`, `an_unfocused_window_leaves_a_taken_size_alone`,
    `a_window_with_the_overview_open_takes_nothing_back`,
    `a_terminal_newly_shown_at_another_size_is_sized_while_unfocused`,
    `closing_the_overview_after_typing_into_its_own_terminal_takes_the_size_back`,
    `a_size_the_pane_asked_for_and_not_yet_got_is_drawn_on_its_grid`, `a_smaller_terminal_is_drawn_bottom_left`,
    `a_larger_terminal_takes_clicks_on_the_rows_its_pane_shows` and
    `a_press_beside_an_anchored_terminal_only_focuses_its_pane` and
    `a_take_back_the_window_never_saw_land_goes_out_again_when_focused` and
    `closing_the_overview_of_an_unfocused_window_gives_its_own_terminals_size_back`
    (`crates/witty-ui/src/app/pane_size_tests.rs`);
    `a_takeover_seen_before_our_size_is_taken_back`, `a_size_from_before_the_last_one_sent_is_no_takeover`,
    `a_terminal_is_sized_elsewhere_from_a_takeover_until_seen_at_the_pane_size`,
    `a_takeover_at_the_panes_own_size_is_adopted`,
    `a_take_back_held_at_the_previews_size_is_sent_again_when_in_use_anew` and the `drawn_rect` tests
    (`crates/witty-ui/src/term_view/tests.rs`).
  - Paint: `a_larger_terminal_paints_its_bottom_rows_cut_at_the_pane` and
    `a_new_terminal_awaiting_its_panes_size_paints_on_the_grid` (`app/gpu_tests/paint.rs`, GPU, ignored by default);
    `a_rect_above_the_screen_keeps_its_size` (`crates/witty-render/src/pipeline/viewport.rs`).

## Revisions

- 2026-12-21 (#769). Decision replaced:

  > - **Looking changes nothing.** Opening the Overview, selecting a row, or moving the keyboard into the preview sends
  >   no resize.

  The owner wants to read a previewed terminal whole without typing into it. A half-second rest keeps walking the
  list from resizing every terminal it passes.
- 2026-12-21 (#771). Decision replaced:

  > - **The terminal keeps the size of whatever used it last.** Leaving the preview or closing the Overview gives
  >   nothing back.

  Context replaced:

  > - **The program redraws on every resize.** This is the real cost. Protocol 17 resized twice per peek: when the
  >   keyboard entered the preview and when it left. Resizing once each time a different place takes a terminal over
  >   costs one redraw, as tmux's `window-size latest` does.

  Accepted cost replaced:

  > - A terminal the preview rests on gets one redraw, and what it prints while at the box's size stays wrapped at
  >   that width. Each window drag or box change that settles resizes it once more.

  The owner wants a terminal the preview leaves to return to its own size at once, not when its window is next used.
