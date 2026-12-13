# 0025. The kitty keyboard switch and input methods

- Status: Accepted; amended 2026-12-09: the server follows `[keyboard] kitty_protocol` live; a change applies to terminals started afterwards without a restart; amended 2026-12-12: the input method is off when no terminal has the keyboard; amended 2026-12-12: the search bar and the Overview's search box take input-method text (#161)
- Date: 2026-12-09
- Deciders: owner, Claude session

## Context
Programs ask terminals for precise keys (Shift+Enter, Ctrl+I apart from Tab, a bare Esc, key releases) through the kitty keyboard protocol, and users of Chinese, Japanese and Korean input methods need composition at the cursor. Spec §7.2. Plan: `docs/superpowers/plans/2026-12-07-v1-input.md`, rescoped after the engine change. Issues #58 and #59.

[ADR-0020](0020-own-vt-engine.md) moved this work. The engine (jetty-vt) owns the kitty flags, their stack and the key encoding; the client sends portable `ClientMsg::Key` and `ClientMsg::Text` and never encodes keys (jetty-vt design §5.1, §5.3). What is left for the host is a switch, and everything about input methods, which stay in the client: only committed text goes to the terminal.

## Decision
- **The host has a switch for the kitty protocol.** `[keyboard] kitty_protocol` (default `true`) is read by the server at start and passed to each new terminal when it is spawned (`ServerConfig::kitty_keyboard`, `SpawnSpec::kitty_keyboard`, `TermState::with_kitty_keyboard`). It applies to terminals started afterwards; changing it needs a server restart to reach every terminal. With it off, the engine tracks no kitty flags and does not answer `CSI ? u`, so a program's `CSI ? u` then DA1 probe sees only the DA1 reply and uses legacy keys. Jetty keeps no kitty state and scans no PTY bytes for it.
- **`[keyboard] ime`** (default `true`) is read by the client and applies live.
- **In a terminal the preedit is drawn in the grid.** `TermView` saves the cells the preedit covers and re-applies it after each server update (the cursor is the IME caret). The whole preedit is underlined and the range the input method is converting is inverse. It never wraps: it shifts left to end at the last column, shows its tail when longer than the row, and never splits a wide character. The overlay is display-only: it changes no positions or row starts, and selection and range checks read the saved real cells, so the preedit never reaches the clipboard. The renderer draws it with the grid's font chain, which has CJK glyphs; egui's bundled fonts have none. Widths come from `unicode-width` at the version the engine pins, so client and server agree.
- **Availability.** The window enables the input method only while all of these hold: `[keyboard] ime` is on, the terminal area has focus, the window has focus, and something that takes text has the keyboard: a terminal (`IMEPurpose::Terminal`), the search bar, or the Overview's search box while the Overview's keys are in it (both `IMEPurpose::Normal`). A dialog, menu mode, resize mode, select mode and the rest of the Overview (its list, other toolbar items and preview, #472) take none. The search bar and the Overview's search box are painted, not egui text fields, so they do not take egui's focus. Text fields (the palette, dialogs) are egui's own and set their input method themselves, so `[keyboard] ime` and these conditions do not reach them. In a terminal the candidate window opens at the cursor cell. The preedit clears on an empty preedit, a commit, focus loss, and a change of the keyboard's terminal. When a preedit starts, the view scrolls to the bottom.
- **In the search bar and the Overview's search box** a commit is typed into the field (the bar searches again, as for typing) and never reaches a terminal. The field draws the preedit after its text in its own font, underlined, with the range the input method is converting on the selection colour, and the caret at the end of that range; the platform is told the field's rect and caret as the field was drawn that frame. Keys during a preedit edit nothing, as in a terminal. A composition belongs to what had the keyboard when it started: when the keyboard moves between a terminal and a field, or the field closes, it ends as below.
- **The keyboard moving ends a composition.** The preedit shows only in the terminal or field that has the keyboard. When the keyboard moves mid-composition, the window asks egui to interrupt the composition for one frame, clears the overlay, and drops the input method's events until the interrupt goes out, so nothing is typed into what has the keyboard now.
- **Commits are `ClientMsg::Text`.** A commit goes to the keyboard's terminal as text, the same path as text with no key behind it.
- **Keys during a preedit.** While a preedit shows, key presses and repeats and `Text` events do not reach the terminal. Key releases pass on to `KeyRouter`, which sends a release only for a press it sent, so no key sticks under the kitty event-types flag.

## Alternatives considered
- **A client key encoder with flags on the wire.** Rejected by [ADR-0020](0020-own-vt-engine.md): the engine encodes with its live flags, so there is no race and no second encoder.
- **A runtime switch for kitty.** The engine takes it at construction; a switch that changes under live terminals would need engine support nothing else wants.
- **An egui overlay for the preedit.** Rejected: egui's fonts have no CJK glyphs, and the glyphs would not match the grid's.
- **Finishing a composition on a keyboard move by typing it.** Rejected: text would reach a terminal the user did not mean.

## Consequences
- Shift+Enter in Claude Code, and unambiguous Esc and Ctrl+I in Neovim and Helix, depend on the engine; the switch only lets a user turn them off.
- Any new mode or field that takes keys must update the input method's target (`target_of`).
- Known limit: egui's fonts have no CJK glyphs, so CJK text in the search bar and the Overview's search box, composing or committed, shows as boxes (#471).
- A key release arrives for a press the terminal received, never for one a shortcut, menu mode or a dialog took.
- Known limit, not measured: an input method that sends its events in a later frame than the interrupt still reaches the new terminal. A late commit would be typed there. A late non-empty preedit would start a new composition in the new terminal, and while it shows Jetty consumes every key press and text (D11) until an empty preedit, a click or focus loss, so the terminal would seem to stop taking keys. egui-winit forwards no enable/disable signal, so Jetty cannot tell these events from new ones. A later guard could drop a non-empty preedit that arrives with nothing showing in the one frame after an interrupt.
- Nothing here has been run against a real input method or a real kitty-aware program; the owner's checks are in the plan's Results.
- The preedit re-overlay while a program streams output is unmeasured.
