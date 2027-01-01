# 0051. The input method serves what takes text, and nothing else

- Status: Accepted; revised 2026-12-31 (#855); revised 2027-01-01 (#855)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0025 enabled the input method for terminals only, and off while "the search bar or Overview is open". So a commit
in the search bar was dropped and the Overview's search box could not compose (#161), and text typed into the
Overview's preview could not be composed (#472). The availability rule also left the input method on in a window
where no terminal had the keyboard, so a composition could start and its commit went nowhere (#453). All three were
fixed on 2026-12-12 and recorded as amendments on ADR-0025's status line.

## Decision
This supersedes ADR-0025's Availability bullet as accepted (the input method "for terminals … only while … no dialog,
menu mode, resize mode, select mode, search bar or Overview is open"), its "The preedit shows only in the terminal that
has the keyboard", and its Consequence "Any new mode that takes keys must update the input-method availability
predicate (`ime_allowed`)".

- **The input method has a target**: the terminal that has the keyboard, the terminal the Overview's preview shows
  while the Overview's keys are in the preview (both `IMEPurpose::Terminal`), the open search bar, or the Overview's
  search box while the Overview's keys are in it (both `IMEPurpose::Normal`). A dialog, menu mode, another keyboard
  mode, the rest of the Overview (its list and other toolbar items) and a window where nothing has the keyboard have
  none, and the input method is off. It runs only with a target, `[keyboard] ime` on and the window and the terminal
  area focused.
- **A window that loses the focus does not turn the input method off.** A composition ends with the usual
  interrupt, and what the input method still sends is dropped. A dialog and the other owners of the keys do turn it off,
  since they need the letters it would take.
- **Turning the input method off keeps its state, on X11 through a patched winit** (ADR-0038). winit 0.30.13 makes a new
  input context each time, and fcitx5 starts each one in Latin. The fork keeps the context and resets it. While the
  input method still works on keys it makes a new one as before, so that their text cannot reach another terminal.
- **In the search bar and the Overview's search box a commit is typed into the field** (the bar searches again) and
  never reaches a terminal. The field draws the preedit after its text in its own font, underlined, and tells the
  platform where its caret is. Keys during a preedit edit nothing.
- **In the Overview's preview the preedit is drawn into the screen the preview paints**: the window's own view of the
  previewed terminal when the window shows it, else the streamed screen. The preview copies it with the cells, so the
  crop and the column follow (ADR-0043) keep it in view; while a preedit is drawn the follow tracks its caret whether
  or not the program shows its cursor. The platform is told the preview's grid rect and the caret's cell in that copy.
  When the screen the preview paints changes, the preedit moves to the new one. A commit goes to the previewed
  terminal as `ClientMsg::Text`, the path the preview's typed text takes, never to the window's keyboard terminal.
  Keys during a preedit do not reach the previewed terminal, and a preedit starting in the preview does not scroll it.
- **A composition belongs to its target.** The keyboard moving between a terminal, the preview and a field, the
  selection moving to another row, or the field or the Overview closing ends it with the same interrupt as a move
  between terminals.
- A new mode or field that takes keys updates `target_of`.

## Alternatives considered
- **egui text fields for the search bar and the box.** They would take egui's focus from the terminal area, and the
  terminal's keyboard routing with it.
- **Leave the input method on with no target.** A commit then has nowhere to go (#453).
- **A preview's commit through the window's text path** (`send_text`). It aims at the window's keyboard terminal, not
  the previewed one.

## Consequences
- Code: `target_of`, `allowed` and `ImeTarget` (`crates/witty-ui/src/app/ime.rs`); the fields' text and preedit
  (`crates/witty-ui/src/field_text.rs`); the preview's copy and its column follow (`PreviewGrid`,
  `crates/witty-ui/src/overview/preview_state.rs`).
- Tests: `the_input_method_runs_only_when_a_terminal_or_a_field_owns_the_keys`,
  `a_window_that_loses_the_focus_leaves_the_input_method_on` and
  `the_input_method_is_off_with_no_terminal` (`crates/witty-ui/src/app/ime_tests.rs`);
  `ime_is_allowed_only_with_a_target` and `the_overview_serves_its_preview_while_the_preview_has_the_keys`
  (`ime.rs`);
  `a_commit_in_the_search_bar_goes_into_its_query`, `a_commit_in_the_overviews_search_box_goes_into_its_query`,
  `keys_during_a_preedit_edit_nothing_in_the_search_bar`, `the_platform_is_told_where_the_search_bars_caret_is`,
  `the_search_bar_closing_ends_its_composition`, `a_terminal_composition_ends_when_the_search_bar_opens` and
  `the_overview_runs_the_input_method_only_in_its_search_box` (`crates/witty-ui/src/app/ime_field_tests.rs`);
  `a_commit_in_a_focused_preview_goes_to_its_terminal_as_text`, `a_preedit_shows_in_the_preview_at_the_cursor`,
  `a_preedit_past_the_box_edge_keeps_the_caret_in_the_preview`, `selecting_another_row_ends_the_previews_composition`,
  `the_keys_leaving_the_preview_end_its_composition`, `the_overview_closing_ends_the_previews_composition`,
  `the_preedit_follows_the_preview_from_the_streamed_screen_to_the_windows`,
  `the_preedit_follows_the_preview_from_the_windows_screen_to_the_streamed_one` and
  `keys_during_a_preedit_do_not_reach_the_previewed_terminal` (`crates/witty-ui/src/app/ime_preview_tests.rs`);
  `a_focused_preview_follows_a_preedits_caret_under_a_hidden_cursor`
  (`crates/witty-ui/src/overview/preview_state_tests.rs`).
- Nothing here has been run against a real input method by a test.
- Known limit: on X11, a dialog, menu mode or another owner of the keys within about a second of a half-typed word can
  still make fcitx5 fall back to Latin.

## Revisions
- 2027-01-01 (#855): the pinned winit keeps the input context, so a dialog no longer makes fcitx5 fall back to Latin.
  Replaced: "On X11 winit turns it off and on by making a new input context, and fcitx5 starts each one in Latin. A dialog
  and the other owners of the keys still turn it off", and the known limit "on X11 a dialog, menu mode or another owner of
  the keys still makes fcitx5 fall back to Latin (#855). That needs a change in winit."
- 2026-12-31 (#855): added the item on a window that loses the focus, its test and the known limit. Nothing replaced.
  Why: after each change to another window and back, the user had to switch the input method on again.
