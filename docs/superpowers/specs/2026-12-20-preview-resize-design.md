# Typing in the Overview's preview resizes its terminal

This reopens ADR-0043 ("a preview never resizes the terminal it shows") and replaces it with a new ADR.

## Why

A terminal wider than the preview box is cropped. You can't read an agent's whole reply or see the full
line you're typing. The cropped view follows the cursor's column, but the rest of the screen is still cut off.
A preview that fits shows the whole terminal at the normal font size.

ADR-0043 reversed the protocol-17 version (2026-12-09 to 2026-12-12) for three reasons. Here is what each one
amounts to:

- **The program redraws on every resize.** This is the real cost. Protocol 17 resized twice per peek: once
  when the keyboard entered the preview and once when it left. This design resizes once each time a different
  place takes the terminal over. That matches tmux's `window-size latest`, which people use without trouble.
- **The scrollback reflows under the terminal lock (#394).** A window resize costs the same today. That cost
  belongs to #394 and the perf wave, not to this change.
- **Output printed while narrow stays narrow.** This is ordinary terminal behaviour after any resize.

## What the user sees

- **Looking changes nothing.** Opening the Overview, selecting a row, or moving the keyboard into the preview
  does not resize anything.
- **Typing resizes.** The first key, text or paste sent into the preview resizes the terminal to the preview
  box's size. That happens only if the terminal's size differs from the box. The program redraws at that size,
  so the preview shows all of it without cropping.
- **The terminal keeps the size of whatever used it last.** Leaving the preview or closing the Overview gives
  nothing back.
- **The terminal's own window takes the size back when you use it.** Using it means the window is focused, its
  Overview is closed, and that terminal is in its active tab. The window then sends its pane's size if the
  terminal's size differs.
- **Until then, the own window shows the terminal at its real size, anchored bottom-left.** If the terminal
  is smaller than the pane, the space above it and to its right is the pane's background. If it is larger
  (possible when the box was larger), the window shows the bottom rows and the left columns. Nothing labels
  this for now. We'll add a label if it still confuses people.

```
┌─ pane ──────────────────────┐
│                             │
│ ~/witty $ claude    │       │
│ > working on #394…  │       │
│ ▌                   │       │
└─────────────────────────────┘
```

- A terminal that no window shows follows the same rule: whatever typed into it last set its size.

## Goals, non-goals, anti-goals

- Goal: a preview you type into shows the whole terminal at the window's font size.
- Goal: at most one resize each time a different window or preview takes a terminal over.
- Non-goal: making the reflow cheaper (#394). Non-goal: a label or indicator on a pane whose terminal is
  sized elsewhere.
- Anti-goal: any resize caused by looking (selecting, hovering, focusing the preview, opening the Overview).
- Anti-goal: two windows trading a terminal's size back and forth without the user switching between them.
- Anti-goal: freezing or hiding a terminal's live output in its own window while it is sized elsewhere.

## Approaches considered

- **Resize on typing; the last place used keeps the size** (chosen). One resize per takeover. The program
  sees the same thing as a window drag. It is simple on the wire (see the code section below).
- **Protocol 17: hold the size while the preview has the keys, then hand it back.** Rejected: two resizes per
  peek, plus `ReleasePreviewSize`, `SizeReleased` and a size-holder on each side.
- **Scale the terminal into the box with a second, smaller glyph atlas.** Rejected: at the box's usual 0.37
  to 0.5 scale the text can't be read.
- **Re-wrap lines at the preview's width in the client only.** Rejected: it breaks full-screen programs'
  layout.
- **Freeze the own window's last frame while the terminal is sized elsewhere.** Rejected: it adds a snapshot
  and a resync, and a live agent looks hung.

## How it fits the code today

- The server takes a resize only from a window whose workspace holds the terminal (`Router::resize` through
  `guarded`, `Reach::Workspace`, `crates/witty-server/src/router/commands.rs`). `Reach::Shown` includes the
  preview and serves typing.
- A pane sends `ClientMsg::Resize` only when its own computed size changes (`Mirror::resize_changed` in
  `crates/witty-ui/src/app/panes.rs`). It never sends to take a size back.
- The Overview is a sheet over the whole window, and the pane pass keeps running underneath it
  (`the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed`).
- A new terminal starts at 80×24 (`INITIAL_SIZE`, `crates/witty-server/src/router.rs`) until a window sends
  a size.
- The preview crops with `visible_rows` and `visible_cols` (`crates/witty-ui/src/overview/preview_state/grid.rs`).

## Decided

- **No new wire messages.** The preview sends the existing `ClientMsg::Resize`. The server accepts a resize
  from a window that previews the terminal (`Reach::Shown`) as well as from its own window. This includes a
  terminal no window shows. The last resize wins, and no size is handed back over the wire. Each client
  decides when to send, from the terminal's current size, which it already has from updates. Bump the
  protocol version for the changed rule. Add no compatibility code: v1 is a private release candidate.
- **Resizes get their own ordering in the server, separate from the scroll turn** (Claude's call). `OpTurn`
  (`crates/witty-server/src/term_op.rs`) runs a terminal's scroll and resize ops only for the window last
  given the terminal. Its owned-window check alone would drop the preview's resize as `Ready::Gone`. Scrolls
  keep that turn unchanged. Resizes from any window allowed to send them apply in the order the router
  received them, so "last resize wins" holds across windows. How is left to the builder.
- **The preview sends its size before the first key, text or paste that differs** from the terminal's size,
  and again while it keeps typing if the box changes size.
- **A window keeps sending its own size changes as today while the terminal is at the size it last sent**
  (Claude's call). This covers unfocused windows, new tabs, restored windows, tiling and DPI changes, so a
  terminal never sits at 80×24 waiting for focus. A window holds back only when the terminal's current size
  shows that something else resized it since.
- **A window takes the size back while it is in use**: it is focused, its Overview is closed, and the
  terminal is in its active tab. While in use, it sends its pane size whenever the terminal's size differs.
  This is checked continuously, not only on entering the state (Claude's call). It covers the race where the
  preview's size reaches the window after the window was focused. Ping-pong needs focus to move, because
  typing in a preview needs its window focused. A window with its Overview open never takes a size back, so a
  layout change underneath cannot take it from the preview being typed into.
- **A pane draws a terminal of a different size anchored bottom-left**, cropping from the top and right when
  the terminal is larger.
- **A new ADR supersedes ADR-0043.** ADR-0043's status line points to the new ADR. Update the spec's preview
  text (`2026-12-04-agent-terminal-design.md`) and module docs that say a preview never resizes.
- **Keep the preview's crop and cursor-following** for the moments before the first key, and for any
  terminal larger than the box when typing has not resized it.

## Left to the builder

- Whether the "send if the terminal's size differs" check lives in `Mirror`'s resize bookkeeping or beside it.
- How the bottom-left anchoring is expressed in the pane's paint rect and in hit-testing for mouse,
  selection and links.
- The protocol number and where the rule change is recorded in `witty-protocol`.
- Which ADR-0043 tests are reversed and which keep their meaning. For example,
  `focusing_the_preview_sends_no_resize` stays and `a_preview_resize_of_a_shown_terminal_is_dropped` flips.
  `the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed` still holds when the preview has not
  resized the terminal.
- How the server orders resizes (a per-terminal sequence on the router, or another way) without changing the
  scroll turn.
