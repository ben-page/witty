# 0051. The input method serves what takes text, and nothing else

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0025 enabled the input method for terminals only, and off while "the search bar or Overview is open". So a commit
in the search bar was dropped and the Overview's search box could not compose (#161). The availability rule also left
the input method on in a window where no terminal had the keyboard, so a composition could start and its commit went
nowhere (#453). Both were fixed on 2026-12-12 and recorded as amendments on ADR-0025's status line.

## Decision
This supersedes ADR-0025's Availability bullet as accepted (the input method "for terminals … only while … no dialog,
menu mode, resize mode, select mode, search bar or Overview is open"), its "The preedit shows only in the terminal that
has the keyboard", and its Consequence "Any new mode that takes keys must update the input-method availability
predicate (`ime_allowed`)".

- **The input method has a target**: the terminal that has the keyboard (`IMEPurpose::Terminal`), the open search bar,
  or the Overview's search box while the Overview's keys are in it (both `IMEPurpose::Normal`). A dialog, menu mode,
  another keyboard mode, the rest of the Overview (its list, other toolbar items and preview, #472) and a window where
  nothing has the keyboard have none, and the input method is off. It runs only with a target, `[keyboard] ime` on and
  the window and the terminal area focused.
- **In the search bar and the Overview's search box a commit is typed into the field** (the bar searches again) and
  never reaches a terminal. The field draws the preedit after its text in its own font, underlined, and tells the
  platform where its caret is. Keys during a preedit edit nothing.
- **A composition belongs to its target.** The keyboard moving between a terminal and a field, or the field closing,
  ends it with the same interrupt as a move between terminals.
- A new mode or field that takes keys updates `target_of`.

## Alternatives considered
- **egui text fields for the search bar and the box.** They would take egui's focus from the terminal area, and the
  terminal's keyboard routing with it.
- **Leave the input method on with no target.** A commit then has nowhere to go (#453).

## Consequences
- Code: `target_of`, `allowed` and `ImeTarget` (`crates/jetty-ui/src/app/ime.rs`); the fields' text and preedit
  (`crates/jetty-ui/src/field_text.rs`).
- Tests: `the_input_method_runs_only_when_a_terminal_or_a_field_owns_the_keys` and
  `the_input_method_is_off_with_no_terminal` (`crates/jetty-ui/src/app/ime_tests.rs`);
  `ime_is_allowed_only_with_a_target` (`ime.rs`);
  `a_commit_in_the_search_bar_goes_into_its_query`, `a_commit_in_the_overviews_search_box_goes_into_its_query`,
  `keys_during_a_preedit_edit_nothing_in_the_search_bar`, `the_platform_is_told_where_the_search_bars_caret_is`,
  `the_search_bar_closing_ends_its_composition`, `a_terminal_composition_ends_when_the_search_bar_opens` and
  `the_overview_runs_the_input_method_only_in_its_search_box` (`crates/jetty-ui/src/app/ime_field_tests.rs`).
- The Overview's preview takes no input-method text (#472).
- Nothing here has been run against a real input method by a test.
