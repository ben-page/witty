# 0043. A preview never resizes the terminal it shows

- Status: Superseded by [0066](0066-typing-in-a-preview-resizes-its-terminal.md) (typing in a preview resizes its terminal)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0021 let a window's Overview preview a terminal and type into it, but "never resize, scroll or send mouse", and
made an Overview-only window an observer that "never resize[s] a PTY". A preview drawn at another window's size cuts
long lines off at its right edge, so protocol 17 (2026-12-09) let a preview resize its terminal while it held the
keyboard: the server recorded the window holding the size, and leaving the preview sent `ReleasePreviewSize`, after
which the window showing the terminal was told `SizeReleased` and sent its own size again. That was recorded as an
amendment on ADR-0021's status line.

Every focus and every release of the preview was then a resize: the program got SIGWINCH and redrew in its own window
(vim or a coding agent's interface), the whole history reflowed under the terminal lock (#394), and output arriving
meanwhile wrapped at the preview's width for good (#463). On 2026-12-12 (protocol 26) the owner reversed the
amendment, also recorded on ADR-0021's status line.

## Decision
This supersedes ADR-0021's protocol-17 amendment and its 2026-12-12 reversal, both recorded on its status line. It
restates ADR-0021's "never resize" for a preview, focused or not.

- **A preview never resizes the terminal it shows**, whether or not it has the keyboard, in a window or an empty
  window. A look does not change what the program sees.
- **The server resizes a terminal only for a window whose workspace holds it.** A resize from any other window, a
  previewing one included, is dropped. A terminal no window shows keeps the last size a window gave it.
- **The preview draws the terminal at its own size, cropped to the box**: the rows that keep the cursor in view, and
  the columns from the left. While the preview has the keyboard it follows the cursor's column instead, moving only
  when the cursor crosses an edge, so typed text past the right edge stays in view. The first column drawn resets when
  the terminal, its size or the focus changes.
- A preview still never scrolls its terminal or sends mouse; typing, pasting and focus reports reach it (ADR-0021).

## Alternatives considered
- **A focused preview holds its terminal's size** (protocol 17). Rejected for the SIGWINCH, the reflow and the
  wrapping above; it also cost two wire messages and a module on each side.
- **Scale the terminal into the box.** A full-width terminal in a window of the same size scales to about 0.37 to 0.5,
  and the glyph atlas has one mip level with linear filtering: the text is not legible and 1-pixel lines drop out. A
  crisp smaller font needs a second atlas.
- **Let a preview resize a terminal no window shows.** Two rules instead of one, and the reflow stays for those
  terminals.

## Consequences
- Wire: protocol 26 removes `ClientMsg::ReleasePreviewSize` and `ServerMsg::SizeReleased`; the variants after each
  are renumbered (`crates/witty-protocol/src/lib.rs`).
- Code: `Router::resize` runs through `guarded`, which reaches only the window's workspace (`Reach::Workspace`);
  `Reach::Shown`, which includes the preview, serves typing and not resizing
  (`crates/witty-server/src/router/commands.rs`). `visible_rows` and `visible_cols`
  (`crates/witty-ui/src/overview/preview_state.rs`).
- Tests: `a_preview_resize_of_a_shown_terminal_is_dropped`,
  `a_preview_resize_of_a_terminal_no_window_shows_is_dropped` and
  `a_resize_of_a_terminal_not_previewed_is_still_dropped` (`crates/witty-server/tests/overview.rs`);
  `focusing_the_preview_sends_no_resize`, `the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed` and
  `typing_past_the_edge_of_a_focused_preview_keeps_the_cursor_in_the_box` (`crates/witty-ui/src/app/overview_tests.rs`);
  `visible_cols_keeps_the_cursor_column`, `an_unfocused_preview_stays_anchored_left`,
  `a_focused_preview_shows_the_cursor_column` and `a_preview_recrops_when_its_terminal_is_resized`
  (`crates/witty-ui/src/overview/preview_state_tests.rs`); `overlay_never_sends_resize`
  (`crates/witty-ui/src/overview/overlay_tests.rs`).
- A terminal wider or taller than the box shows cropped text while you type in it; all of it is in the terminal's own
  window.
