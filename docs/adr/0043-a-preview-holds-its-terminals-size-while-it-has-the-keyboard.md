# 0043. A preview holds its terminal's size while it has the keyboard

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0021 let a window's Overview preview a terminal and type into it, but "never resize, scroll or send mouse", and
made an Overview-only window an observer that "never resize[s] a PTY". A preview drawn at another window's size cuts
long lines off at its right edge, so what the user typed into it could not be read. The owner approved a fix in the UI
feedback round (2026-12-09); it shipped as protocol 17 and was recorded as an amendment on ADR-0021's status line.

## Decision
This supersedes ADR-0021's "may type into it, never resize, scroll or send mouse" as to resizing, and "never resize a
PTY" for an `AttachTo::Overview` window's preview. A preview still never scrolls its terminal or sends mouse.

- **While the keyboard is in the preview, the window resizes the previewed terminal to the preview's fit**, and sends
  the fit again when it changes. An empty window's Overview does the same. The window's own pane pass sends no resize
  for a held terminal, so the two never fight.
- **The server records who holds the size, never the size.** A preview's resize of a terminal outside its window's
  workspace makes that window the terminal's size holder; the latest such resize wins. The window showing the terminal
  may still resize it meanwhile.
- **The hold ends** when the keyboard leaves the preview, the preview moves to another terminal, the Overview or the
  window closes, the connection ends, or the terminal ends. For a terminal of another workspace the window sends
  `ReleasePreviewSize`, and the server sends `SizeReleased` to the window whose workspace holds the terminal, which
  sends its own size again. A terminal of the window's own workspace gets its size back from that window directly.
- A resize from a window that neither shows nor previews the terminal is still dropped.

## Alternatives considered
- **Draw the preview at the owning window's size.** The ADR-0021 behaviour: long lines cut off at the preview's edge.
- **The server keeps each terminal's last size and restores it.** Rejected: server state for what the owning window
  already knows, and a second source of truth for the size.

## Consequences
- Wire: `ClientMsg::ReleasePreviewSize` and `ServerMsg::SizeReleased` (protocol 17).
- Code: `PreviewHolds`, `Router::hold_preview_size` and `Router::end_preview_hold`
  (`crates/jetty-server/src/router/preview_hold.rs`); `ClientApp::sync_preview_hold` and `ClientApp::size_released`
  (`crates/jetty-ui/src/app/preview_hold.rs`).
- Tests: `a_preview_resize_reaches_the_terminal`, `releasing_tells_the_owner`, `moving_the_preview_releases`,
  `disconnecting_releases`, `closing_the_holders_window_releases`, `a_release_from_a_former_holder_is_ignored`,
  `exited_terminal_clears_its_hold`, `an_empty_window_preview_resizes_releases_and_leaves` and
  `a_resize_of_a_terminal_not_previewed_is_still_dropped` (`crates/jetty-server/tests/overview.rs`);
  `focusing_the_preview_resizes_to_its_fit`, `the_pane_pass_leaves_a_held_terminal_alone`,
  `releasing_another_windows_terminal_sends_release` and `size_released_resends_the_pane_size`
  (`crates/jetty-ui/src/app/preview_hold_tests.rs`).
- While a preview holds a terminal, the window that shows it draws it at the preview's size.
- A reconnect drops the hold silently: the server ended it with the old connection.
